//! The program against a service that the test plays, with a real pipe and real clients.

use super::*;
use std::fs;
use std::os::windows::io::AsHandle;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::frame::{Side, encode};
use tasklumen_ipc::msg::{Error, GrantState, Hello, PROTO};
use tasklumen_ipc::names::pipe;
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::sd::instance_pipe;
use tasklumen_ipc::win::server::channel::Channel;
use tasklumen_ipc::win::server::{Listener, Pipe};
use tasklumen_ipc::win::token::Token;
use tasklumen_ipc::win::wait::wait_any;

const SOON: Duration = Duration::from_secs(10);
const REQUEST: GrantRequestId = GrantRequestId([5; 16]);

/// Says hello, gives one answer after the other, and ends the connection. The result is what it
/// was asked.
fn serve(pipe: &Pipe, answers: Vec<Reply>) -> Vec<Request> {
    let hello = Reply::Hello {
        proto: PROTO,
        service_version: BStr::new("1.2.3").unwrap(),
        grant: GrantState::None,
    };
    let mut channel = Channel::new(pipe, Side::Server).unwrap();
    let mut asked = Vec::new();
    for answer in std::iter::once(hello).chain(answers) {
        let frame = loop {
            match channel.receive() {
                Ok(Some(frame)) => break frame,
                Ok(None) => {
                    let came = wait_any(&[channel.readable()], Some(SOON)).unwrap();
                    assert!(came.is_some());
                }
                Err(_) => return asked,
            }
        };
        asked.push(frame.read().unwrap());
        channel.send(encode(frame.seq, &answer).unwrap()).unwrap();
        while channel.is_sending().unwrap() {
            wait_any(&[channel.sent()], Some(SOON)).unwrap();
        }
    }
    asked
}

/// A connection to a service that answers with this.
fn connect(folder: &Path, answers: Vec<Reply>) -> (Connected, JoinHandle<Vec<Request>>) {
    let user = Token::of_this_process().unwrap().facts().unwrap().user;
    let name = pipe::service(random::nonce().unwrap());
    // Windows gives what an administrator creates to all administrators.
    let sddl = format!("O:{user}{}", instance_pipe(&user));
    let waiting = Listener::new(&name, &sddl).unwrap().listen().unwrap();
    let service = thread::spawn(move || {
        let came = wait_any(&[waiting.as_handle()], Some(SOON)).unwrap();
        assert!(came.is_some());
        serve(&waiting.accept().unwrap(), answers)
    });
    let service_process = std::process::id();
    let client = Client::connect_to(&name, &user, service_process, Role::Approver).unwrap();
    let world = Connected {
        install: Install::at(folder.to_owned()),
        service: client,
    };
    (world, service)
}

/// A client that runs until the test ends.
struct Program(Child);

impl Program {
    /// A copy of this test program, which does nothing.
    fn start(path: &Path) -> Self {
        fs::copy(std::env::current_exe().unwrap(), path).unwrap();
        let test = "win::tests::a_client_that_waits";
        let child = Command::new(path)
            .args([test, "--exact", "--ignored"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        Self(child.unwrap())
    }

    fn target(&self) -> Reply {
        let process = Process::open(self.0.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
        Reply::GrantTarget {
            client: process.id().unwrap(),
            session: process.session().unwrap(),
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Alone it does nothing.
#[test]
#[ignore = "a part of other tests"]
fn a_client_that_waits() {
    let _ = std::io::stdin().read_line(&mut String::new());
}

fn inspect() -> Request {
    Request::InspectGrant { request: REQUEST }
}

#[test]
fn an_installed_client_gets_the_approval() {
    let folder = tempfile::tempdir().unwrap();
    let version = folder.path().join("app-9.9.9");
    fs::create_dir(&version).unwrap();
    for name in [file::APP, file::CLI] {
        let client = Program::start(&version.join(name));
        let (mut world, service) = connect(folder.path(), vec![client.target(), Reply::Ok]);
        // It comes back because the service ends the connection.
        assert_eq!(approve(&mut world, REQUEST), Ok(()));
        let asked = service.join().unwrap();
        let [Request::Hello(Hello { role, .. }), questions @ ..] = &asked[..] else {
            panic!("{asked:?}");
        };
        assert_eq!(*role, Role::Approver);
        let approval = Request::Approve { request: REQUEST };
        assert_eq!(questions, [inspect(), approval], "{name}");
    }
}

#[test]
fn a_client_from_somewhere_else_gets_none() {
    let folder = tempfile::tempdir().unwrap();
    let version = folder.path().join("app-9.9.9");
    fs::create_dir(&version).unwrap();
    let client = Program::start(&version.join(file::APP));
    let copy = Program::start(&folder.path().join(file::APP));
    let mut gone = client.target();
    let mut elsewhere = client.target();
    if let (Reply::GrantTarget { client, .. }, Reply::GrantTarget { session, .. }) =
        (&mut gone, &mut elsewhere)
    {
        // The number belongs to another program now.
        client.start -= 1;
        *session += 1;
    }
    let refused = Reply::Err(Error::NoSuchRequest);
    let no_request = Refused::Service(ClientError::Service(Error::NoSuchRequest));
    for (answer, expected) in [
        (copy.target(), Refused::NotTasklumen),
        (gone, Refused::Gone),
        (elsewhere, Refused::OtherSession),
        (refused, no_request),
        (Reply::Ok, WRONG_ANSWER),
    ] {
        let (mut world, service) = connect(folder.path(), vec![answer, Reply::Ok]);
        assert_eq!(approve(&mut world, REQUEST), Err(expected));
        // With this program the connection ends, and nobody has approved anything.
        drop(world);
        assert_eq!(service.join().unwrap()[1..], [inspect()], "{expected:?}");
    }
}
