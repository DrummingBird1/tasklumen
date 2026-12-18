//! The whole service with real pipes, as a normal user. Only the name of the pipe and its access
//! list are other ones.

use super::*;
use crate::hub::tests::hello;
use crate::win::tests::{Child, NoGuard};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use tasklumen_ipc::frame::{Frame, FrameReader, Side, encode};
use tasklumen_ipc::msg::{self, Error, GrantState, Reply, Request, Role, Streams};
use tasklumen_ipc::win::client::{Client, ClientError};
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::sd::{PIPE_CLIENT_ACCESS, instance_pipe};
use tasklumen_ipc::win::token::{Token, TokenFacts};
use tasklumen_ipc::win::{random, testing};
use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::{
    SECURITY_ANONYMOUS, SECURITY_IDENTIFICATION, SECURITY_IMPERSONATION,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, PROCESS_DUP_HANDLE,
};

const SOON: Duration = Duration::from_secs(20);
/// The level with which our own clients open the pipe.
const NORMAL: u32 = SECURITY_IDENTIFICATION.0;

fn this_program() -> TokenFacts {
    Token::of_this_process().unwrap().facts().unwrap()
}

struct Bench {
    name: String,
    log: Arc<Log>,
    /// What the service counts at the moment.
    counted: Arc<Mutex<Streams>>,
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Bench {
    fn start() -> Self {
        // Nobody lives there.
        Self::installed_in(Path::new(r"C:\Tasklumen is not here"))
    }

    fn installed_in(folder: &Path) -> Self {
        let name = tasklumen_ipc::names::pipe::service(random::nonce().unwrap());
        let user = this_program().user;
        // Windows gives what an administrator creates to all administrators.
        let sddl = format!("O:{user}{}", instance_pipe(&user));
        let install = Install::at(folder.to_owned());
        let log = Arc::new(Log::default());
        let probe = NoGuard::default();
        let counted = probe.counted.clone();
        let stop = Arc::new(Event::unnamed().unwrap());
        let (started, start) = channel();
        let thread = thread::spawn({
            let (name, log, stop) = (name.clone(), log.clone(), stop.clone());
            move || {
                let listener = Listener::new(&name, &sddl).unwrap();
                let version = BStr::new("1.2.3").unwrap();
                let mut server = Server::start(listener, install, version, probe, log).unwrap();
                started.send(()).unwrap();
                server.serve(&stop).unwrap();
                server.stop(SOON, || ());
            }
        });
        start.recv().unwrap();
        Self {
            name,
            log,
            counted,
            stop,
            thread: Some(thread),
        }
    }

    fn connect(&self, role: Role) -> Result<Client, ClientError> {
        Client::connect_to(&self.name, &this_program().user, std::process::id(), role)
    }

    /// For somebody who does not keep to the rules.
    fn open(&self, level: u32) -> File {
        open(&self.name, level)
    }

    /// Whether the end of the service came without an error, and how long it took.
    fn stop(mut self) -> Duration {
        let began = Instant::now();
        self.stop.set().unwrap();
        self.thread.take().unwrap().join().unwrap();
        began.elapsed()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn open(name: &str, level: u32) -> File {
    let mut options = OpenOptions::new();
    options
        .access_mode(PIPE_CLIENT_ACCESS)
        .security_qos_flags(level);
    loop {
        match options.open(name) {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0.cast_signed()) => {
                thread::sleep(Duration::from_millis(1));
            }
            result => return result.unwrap(),
        }
    }
}

/// The next frame. `None`: the service has closed the connection.
fn read_frame(pipe: &mut File) -> Option<Frame> {
    let mut reader = FrameReader::new(Side::Client);
    loop {
        let count = pipe.read(reader.space()).unwrap();
        if count == 0 {
            return None;
        }
        if let Some(frame) = reader.filled(count).unwrap() {
            return Some(frame);
        }
    }
}

/// Everything up to the end of the connection. Fails if the end does not come.
fn rest(mut pipe: File) -> Vec<u8> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        // The service can close the pipe while something is still on its way to it.
        let _ = pipe.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    receiver.recv_timeout(SOON).unwrap()
}

fn sample(client: &mut Client) -> msg::ExtraSample {
    loop {
        match client.next_event(Some(SOON), None).unwrap().unwrap() {
            msg::Event::Sample(sample) => return *sample,
            msg::Event::Dropped { .. } => {}
            other => panic!("{other:?}"),
        }
    }
}

const COUNTERS: Request = Request::Subscribe {
    streams: Streams::DISK,
    interval_ms: 1,
};

#[test]
fn a_client_is_served_until_the_service_stops() {
    let bench = Bench::start();
    let mut client = bench.connect(Role::Ui).unwrap();
    assert_eq!(client.service_version(), "1.2.3");
    let state = client.request(&Request::GrantStatus, SOON);
    assert_eq!(state, Ok(Reply::Grant(GrantState::None)));
    let this = Process::current().unwrap().id().unwrap();
    let details = client.request(&Request::Details { proc: this }, SOON);
    assert_eq!(details, Err(ClientError::Service(Error::NeedGrant)));

    assert_eq!(client.request(&COUNTERS, SOON), Ok(Reply::Ok));
    let read = [(); 2].map(|()| sample(&mut client).procs.iter().next().unwrap().disk_read);
    assert!(read[0] == Some(0) && read[1] > read[0], "{read:?}");
    assert_eq!(*bench.counted.lock().unwrap(), Streams::DISK);
    // Nobody wants them any more, so nobody counts.
    assert_eq!(client.request(&Request::Unsubscribe, SOON), Ok(Reply::Ok));
    let is_quiet = || bench.counted.lock().unwrap().is_empty();
    assert!((0..1000).any(|_| is_quiet() || (thread::sleep(PAUSE / 100), false).1));

    assert!(bench.stop() < SOON);
    let mut last = None;
    let end = loop {
        match client.next_event(Some(SOON), None) {
            Ok(event) => last = event,
            Err(error) => break error,
        }
    };
    assert_eq!(last, Some(msg::Event::Stopping));
    assert_eq!(end, ClientError::Closed);
}

#[test]
fn only_somebody_who_says_who_he_is_gets_an_answer() {
    let bench = Bench::start();
    for (level, is_served) in [
        (SECURITY_ANONYMOUS, false),
        (SECURITY_IDENTIFICATION, true),
        (SECURITY_IMPERSONATION, true),
    ] {
        let mut pipe = bench.open(level.0);
        pipe.write_all(&encode(1, &hello(Role::Ui)).unwrap())
            .unwrap();
        let answer = read_frame(&mut pipe);
        assert_eq!(answer.is_some(), is_served, "{level:?}");
    }
    let records = bench.log.records();
    let mistakes = records.iter().map(|record| record.event);
    assert_eq!(mistakes.collect::<Vec<_>>(), [event::Event::Protocol]);
}

#[test]
fn whoever_says_nothing_has_two_seconds_and_two_places() {
    let bench = Bench::start();
    let began = Instant::now();
    let silent = [(); 3].map(|()| {
        let mut pipe = bench.open(NORMAL);
        // Half a word counts as nothing.
        pipe.write_all(&[4, 0]).unwrap();
        thread::spawn(move || (rest(pipe), began.elapsed()))
    });
    let mut times = silent.map(|thread| {
        let (bytes, time) = thread.join().unwrap();
        assert_eq!(bytes, [0_u8; 0]);
        time
    });
    times.sort();
    let silence = Duration::from_secs(2);
    let [first, second, third] = times;
    assert!(first < silence && second >= silence, "{times:?}");
    assert!(third < silence * 3, "{times:?}");
}

#[test]
fn a_client_that_breaks_the_rules_gets_no_other_word() {
    let bench = Bench::start();
    let too_long = [0xff; 12].to_vec();
    let second_hello = encode(2, &hello(Role::Ui)).unwrap();
    let old_number = encode(1, &Request::GrantStatus).unwrap();
    for mistake in [too_long, second_hello, old_number] {
        let mut pipe = bench.open(NORMAL);
        pipe.write_all(&encode(1, &hello(Role::Ui)).unwrap())
            .unwrap();
        assert!(read_frame(&mut pipe).is_some());
        pipe.write_all(&mistake).unwrap();
        assert_eq!(rest(pipe), [0_u8; 0]);
    }
    let records = bench.log.records();
    let first = records.first().unwrap();
    assert_eq!(first.event, event::Event::Protocol);
    assert_eq!(first.user, Some(this_program().user));
}

#[test]
fn a_client_that_does_not_read_holds_nobody_up() {
    let bench = Bench::start();
    let mut slow = bench.open(NORMAL);
    for (seq, request) in [(1, &hello(Role::Ui)), (2, &COUNTERS)] {
        slow.write_all(&encode(seq, request).unwrap()).unwrap();
    }
    let mut client = bench.connect(Role::Cli).unwrap();
    assert_eq!(client.request(&COUNTERS, SOON), Ok(Reply::Ok));
    for _ in 0..5 {
        let began = Instant::now();
        sample(&mut client);
        client.request(&Request::GrantStatus, SOON).unwrap();
        assert!(began.elapsed() < Duration::from_secs(2));
    }
    // It is told, does not listen, and is left behind.
    let time = bench.stop();
    assert!(time >= GOODBYE && time < GOODBYE * 4, "{time:?}");
    drop(slow);
}

const PIPE: &str = "TASKLUMEN_TEST_PIPE";
const ANSWER: &str = "the answer: ";

/// A client in another process, which the tests below start. Alone it does nothing.
#[test]
#[ignore = "a part of other tests"]
fn a_client_in_another_process() {
    let Ok(name) = std::env::var(PIPE) else {
        return;
    };
    let mut pipe = open(&name, NORMAL);
    let mut ask = |seq, request: &Request| {
        pipe.write_all(&encode(seq, request).unwrap()).unwrap();
        read_frame(&mut pipe).unwrap().read::<Reply>().unwrap()
    };
    ask(1, &hello(Role::Cli));
    let answer = ask(2, &Request::RequestGrant);
    let handle = raw(&pipe).0.addr();
    println!("\n{ANSWER}{handle} {answer:?}");
    // Until the test ends this process, or the service the connection.
    rest(pipe);
}

struct Other {
    process: std::process::Child,
    /// Its end of the pipe, as it knows it.
    handle: usize,
    answer: String,
}

impl Other {
    fn start(program: &Path, bench: &Bench) -> Self {
        let test = "win::server::tests::a_client_in_another_process";
        let mut process = Command::new(program)
            .args([test, "--exact", "--ignored", "--nocapture"])
            .env(PIPE, &bench.name)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        let mut lines = output.lines().map(Result::unwrap);
        let answer = lines.find_map(|line| line.strip_prefix(ANSWER).map(str::to_owned));
        let answer = answer.unwrap();
        let (handle, answer) = answer.split_once(' ').unwrap();
        Self {
            process,
            handle: handle.parse().unwrap(),
            answer: answer.to_owned(),
        }
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn the_connection_ends_with_its_program() {
    let bench = Bench::start();
    let other = Other::start(&std::env::current_exe().unwrap(), &bench);
    // The program has passed the pipe on before it ends.
    let process = Process::open(other.process.id(), PROCESS_DUP_HANDLE).unwrap();
    let mut pipe = HANDLE::default();
    // SAFETY: both processes are open, the other one waits and does not close its handle, and the
    // result outlives the call.
    let pipe = unsafe {
        DuplicateHandle(
            raw(&process),
            HANDLE(std::ptr::without_provenance_mut(other.handle)),
            GetCurrentProcess(),
            &raw mut pipe,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
        .unwrap();
        own(pipe, "copy a pipe").unwrap()
    };
    let mut pipe = File::from(pipe);
    // As long as it runs, whoever has the pipe can use it.
    pipe.write_all(&encode(3, &Request::GrantStatus).unwrap())
        .unwrap();
    thread::sleep(Duration::from_millis(100));
    drop(other);
    let began = Instant::now();
    rest(pipe);
    assert!(began.elapsed() < Duration::from_secs(2));
}

#[test]
fn only_an_installed_program_can_ask_for_an_approval() {
    let folder = tempfile::tempdir().unwrap();
    let version = folder.path().join("app-9.9.9");
    fs::create_dir(&version).unwrap();
    let this = std::env::current_exe().unwrap();
    let [installed, renamed] = ["tl.exe", "other.exe"].map(|name| version.join(name));
    fs::copy(&this, &installed).unwrap();
    fs::copy(&this, &renamed).unwrap();

    let bench = Bench::installed_in(folder.path());
    for (program, is_ours) in [(&installed, true), (&renamed, false), (&this, false)] {
        let other = Other::start(program, &bench);
        let expected = if this_program().elevated {
            // It has the rights already.
            "Grant("
        } else if is_ours {
            "GrantPending"
        } else {
            "Err(ClientNotEligible)"
        };
        let answer = &other.answer;
        assert!(answer.starts_with(expected), "{program:?}: {answer}");
    }
}

fn open_handles() -> u32 {
    let mut count = 0;
    // SAFETY: the value for this process is not closed, and the number outlives the call.
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) }.unwrap();
    count
}

#[test]
fn nothing_stays_behind() {
    let this = "win::server::tests::nothing_stays_behind";
    // No other test may open anything at the same time.
    if let Some(end) = testing::child(this) {
        assert!(end.success());
        return;
    }
    let bench = Bench::start();
    let storm = || {
        for _ in 0..3 {
            let mut client = bench.connect(Role::Ui).unwrap();
            assert_eq!(client.request(&COUNTERS, SOON), Ok(Reply::Ok));
            sample(&mut client);
            let mut broken = bench.open(NORMAL);
            broken.write_all(&[0xff; 12]).unwrap();
            assert_eq!(rest(broken), [0_u8; 0]);
            let mut unknown = bench.open(SECURITY_ANONYMOUS.0);
            unknown
                .write_all(&encode(1, &hello(Role::Ui)).unwrap())
                .unwrap();
            assert_eq!(rest(unknown), [0_u8; 0]);
            drop(bench.open(NORMAL));
        }
        // More than anybody may open. Most of them are turned away at once.
        let flood: Vec<_> = (0..100).map(|_| bench.open(NORMAL)).collect();
        for pipe in flood {
            assert_eq!(rest(pipe), [0_u8; 0]);
        }
        // After a second, others may come again.
        thread::sleep(Duration::from_secs(1));
    };
    storm();
    let before = open_handles();
    storm();
    storm();
    // The last threads are still on their way out.
    let is_back = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(50));
        open_handles() <= before
    });
    assert!(is_back, "{before} before, {} now", open_handles());
}

#[test]
#[ignore = "changes the PC"]
fn an_administrator_acts_with_his_own_rights() {
    testing::only_on_a_disposable_machine();
    let bench = Bench::start();
    let mut client = bench.connect(Role::Cli).unwrap();
    let victim = Child::start();
    let ask = |client: &mut Client, request| client.request(&request, SOON);
    let details = Request::Details { proc: victim.id() };
    let answer = ask(&mut client, Request::RequestGrant).unwrap();
    if answer != Reply::Grant(GrantState::Active) {
        // Nobody sits in front of this machine, so nothing can be done in his name.
        assert_eq!(answer, Reply::Grant(GrantState::PausedLocked));
        let needed = Err(ClientError::Service(Error::NeedGrant));
        assert_eq!(ask(&mut client, details), needed);
        return;
    }
    let Ok(Reply::Details(details)) = ask(&mut client, details) else {
        panic!("no details");
    };
    assert_eq!(details.id, victim.id());
    let action = msg::Action::EndProcess { proc: victim.id() };
    let Ok(Reply::Plan(plan)) = ask(&mut client, Request::Prepare { action }) else {
        panic!("no plan");
    };
    let Ok(Reply::Done { results }) = ask(&mut client, Request::Commit { plan: plan.id }) else {
        panic!("not done");
    };
    let outcomes: Vec<_> = results.iter().map(|result| result.outcome).collect();
    assert_eq!(outcomes, [msg::Outcome::Done]);
}
