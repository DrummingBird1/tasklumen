//! The service as setup registers it, and somebody who pretends to be the service.

use crate::win;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsHandle;
use std::process::Command;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tasklumen_ipc::frame::Side;
use tasklumen_ipc::msg::Role;
use tasklumen_ipc::names::registry;
use tasklumen_ipc::names::service::{NAME, PRIVILEGES};
use tasklumen_ipc::win::client::{Client, RETRY_AFTER};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::registry::{Hive, Lasting, Registry, Value};
use tasklumen_ipc::win::sd::{PIPE_CLIENT_ACCESS, SERVICE_SDDL, instance_pipe};
use tasklumen_ipc::win::server::Listener;
use tasklumen_ipc::win::server::channel::{Channel, Ended};
use tasklumen_ipc::win::sid::Sid;
use tasklumen_ipc::win::testing;
use tasklumen_ipc::win::token::Token;
use tasklumen_ipc::win::wait::wait_any;
use windows::Win32::Foundation::{ERROR_PIPE_BUSY, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

pub(crate) const SOON: Duration = Duration::from_secs(10);
pub(crate) const STOPPED: u32 = 1;

/// Windows can have only one service with this name.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The service, from here to the end of the test.
pub(crate) struct Installed(#[allow(dead_code, reason = "held")] MutexGuard<'static, ()>);

impl Installed {
    pub(crate) fn new() -> Self {
        testing::only_on_a_disposable_machine();
        let installed = Self(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner));
        let program = format!("\"{}\"", env!("CARGO_BIN_EXE_tasklumen-service"));
        sc(&["create", NAME, "binPath=", &program, "start=", "demand"]).unwrap();
        sc(&["privs", NAME, &PRIVILEGES.join("/")]).unwrap();
        sc(&["sdset", NAME, SERVICE_SDDL]).unwrap();
        installed
    }

    /// A number out of what Windows says about the service.
    pub(crate) fn number(&self, name: &str) -> u32 {
        number(name).unwrap()
    }

    pub(crate) fn tell_to_stop(&self) {
        sc(&["stop", NAME]).unwrap();
    }

    /// How long that took.
    pub(crate) fn wait_until_stopped(&self, limit: Duration) -> Duration {
        let began = Instant::now();
        while self.number("STATE") != STOPPED {
            assert!(began.elapsed() < limit, "it still runs");
            thread::sleep(Duration::from_millis(200));
        }
        began.elapsed()
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        // It may have stopped already. This can run after a test has failed, so nothing here may
        // fail once more.
        let _ = sc(&["stop", NAME]);
        let began = Instant::now();
        while number("STATE") != Some(STOPPED) && began.elapsed() < SOON {
            thread::sleep(Duration::from_millis(200));
        }
        let _ = sc(&["delete", NAME]);
        // Setup cannot install anything below a key that only lasts until the restart.
        let machine = Hive::machine();
        for key in [registry::SERVICE, registry::MACHINE] {
            let _ = machine.delete_empty_key(key);
        }
    }
}

/// The program with which Windows manages services.
fn sc(words: &[&str]) -> Result<String, String> {
    let output = Command::new("sc.exe").args(words).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

fn number(name: &str) -> Option<u32> {
    let text = sc(&["queryex", NAME]).ok()?;
    let mut lines = text.lines().filter_map(|line| line.split_once(':'));
    let (_, value) = lines.find(|(found, _)| found.trim() == name)?;
    value.split_whitespace().next()?.parse().ok()
}

/// As our programs do it: the first start can take longer than one try.
pub(crate) fn connect(role: Role) -> Client {
    for pause in &RETRY_AFTER[..2] {
        if let Ok(client) = Client::connect(role) {
            return client;
        }
        thread::sleep(*pause);
    }
    Client::connect(role).unwrap()
}

/// The name of the pipe, as clients find it.
pub(crate) fn published() -> Option<String> {
    let machine = Hive::machine();
    let name = machine.text(registry::SERVICE, registry::PIPE_NAME);
    name.unwrap()
}

pub(crate) fn publish(name: &str) {
    let machine = Hive::machine();
    let key = registry::SERVICE;
    machine.create_key(key, Lasting::UntilRestart).unwrap();
    let name = Value::from_text(name);
    machine.write(key, registry::PIPE_NAME, &name).unwrap();
}

/// What was meant with an access list that Windows has read from a pipe. There "everything" is what
/// it means for a file, and the label could be inherited if there were anything to inherit it from.
pub(crate) fn as_meant(access: &str) -> String {
    access.replace(";FA;", ";GA;").replace("S:AI(", "S:(")
}

/// For somebody who does not keep to the rules.
pub(crate) fn open(name: &str) -> Result<File, WIN32_ERROR> {
    let mut options = OpenOptions::new();
    options
        .access_mode(PIPE_CLIENT_ACCESS)
        .security_qos_flags(SECURITY_IDENTIFICATION.0);
    let began = Instant::now();
    loop {
        let result = options.open(name).map_err(|error| win::code_of(&error));
        if result.as_ref().err() != Some(&ERROR_PIPE_BUSY) || began.elapsed() > SOON {
            return result;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn user() -> Sid {
    let this = Token::of_this_process().unwrap();
    this.facts().unwrap().user
}

/// A pipe that belongs to this user and not to the service.
pub(crate) struct Fake {
    pub(crate) name: String,
    stop: Arc<Event>,
    /// How many have come and gone without a word.
    thread: JoinHandle<usize>,
}

impl Fake {
    pub(crate) fn new(name: String) -> Self {
        let user = user();
        let sddl = format!("O:{user}{}", instance_pipe(&user));
        let stop = Arc::new(Event::unnamed().unwrap());
        let (started, start) = channel();
        let thread = thread::spawn({
            let (name, stop) = (name.clone(), stop.clone());
            move || {
                let mut listener = Listener::new(&name, &sddl).unwrap();
                let mut waiting = listener.listen().unwrap();
                started.send(()).unwrap();
                let mut guests = 0;
                while wait_any(&[stop.as_handle(), waiting.as_handle()], None) == Ok(Some(1)) {
                    let pipe = waiting.accept().unwrap();
                    waiting = listener.listen().unwrap();
                    let mut channel = Channel::new(&pipe, Side::Server).unwrap();
                    while channel.receive() != Err(Ended::Closed) {
                        let came = wait_any(&[channel.readable()], Some(SOON)).unwrap();
                        // As soon as there is one byte, nobody leaves here in silence.
                        assert_eq!((came, channel.receive()), (Some(0), Err(Ended::Closed)));
                    }
                    guests += 1;
                }
                guests
            }
        });
        start.recv().unwrap();
        Self { name, stop, thread }
    }

    /// Ends it. Fails if anybody has said anything.
    pub(crate) fn guests(self) -> usize {
        self.stop.set().unwrap();
        self.thread.join().unwrap()
    }
}
