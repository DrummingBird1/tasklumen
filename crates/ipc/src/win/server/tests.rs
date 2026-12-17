use super::channel::{Channel, Ended};
use super::*;
use crate::bounded::Text;
use crate::frame::{Frame, FrameError, Side, encode};
use crate::msg::{ProcDetails, Reply, Request};
use crate::names::pipe;
use crate::win::client::open;
use crate::win::random;
use crate::win::sd::instance_pipe;
use crate::win::wait::wait_any;
use std::process::{Command, Stdio};
use std::result::Result;
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_CANNOT_IMPERSONATE, ERROR_CANT_OPEN_ANONYMOUS};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAGS_AND_ATTRIBUTES, SECURITY_ANONYMOUS, SECURITY_CONTEXT_TRACKING,
    SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

const SOON: Option<Duration> = Some(Duration::from_secs(10));

fn this_program() -> TokenFacts {
    Token::of_this_process().unwrap().facts().unwrap()
}

fn listener() -> (String, Listener) {
    let name = pipe::service(random::nonce().unwrap());
    let listener = Listener::new(&name, &instance_pipe(&this_program().user)).unwrap();
    (name, listener)
}

/// Both ends of a pipe: ours, and that of a client who allows us this much.
fn pair(level: FILE_FLAGS_AND_ATTRIBUTES) -> (Pipe, Pipe) {
    let (name, mut listener) = listener();
    let waiting = listener.listen().unwrap();
    let client = open(&name, level).unwrap();
    assert_eq!(wait_any(&[waiting.as_handle()], SOON), Ok(Some(0)));
    (waiting.accept().unwrap(), client)
}

fn receive(channel: &mut Channel) -> Result<Frame, Ended> {
    loop {
        if let Some(frame) = channel.receive()? {
            return Ok(frame);
        }
        assert_eq!(wait_any(&[channel.readable()], SOON), Ok(Some(0)));
    }
}

/// Sends one request and reads it. Only then Windows knows who the sender is.
fn say_something(server: &Pipe, client: &Pipe) -> (Channel, Channel) {
    let mut theirs = Channel::new(client, Side::Client).unwrap();
    let mut ours = Channel::new(server, Side::Server).unwrap();
    let request = encode(1, &Request::GrantStatus).unwrap();
    theirs.send(request).unwrap();
    let frame = receive(&mut ours).unwrap();
    assert_eq!(frame.read(), Ok(Request::GrantStatus));
    (ours, theirs)
}

#[test]
fn a_client_that_only_lets_us_look_is_identified() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let _channels = say_something(&server, &client);
    let pid = server.client_process().unwrap();
    let process = Process::open(pid, PROCESS_ACCESS_RIGHTS(0)).unwrap();
    let peer = identify(&server, &process).unwrap();

    let this = this_program();
    assert_eq!(peer.process, Process::current().unwrap().id().unwrap());
    let expected = TokenFacts {
        level: Level::Identification,
        ..this
    };
    assert_eq!(peer.token, expected);
    assert_eq!(server.client_session(), Ok(this.session));
    // The group alone is not enough: a normal program of an administrator is in it as well.
    assert_eq!(peer.is_administrator, this.elevated);
    assert_eq!(peer.has_administrator_rights(), this.elevated);
}

#[test]
fn somebody_who_cannot_be_identified_is_an_error() {
    let this = Process::current().unwrap();
    // This client lets us see who writes, and not who has opened the pipe. Nobody has written yet.
    let (server, client) = pair(SECURITY_IDENTIFICATION | SECURITY_CONTEXT_TRACKING);
    let error = identify(&server, &this).unwrap_err();
    assert!(error.is(ERROR_CANNOT_IMPERSONATE), "{error}");
    drop(client);

    let (server, client) = pair(SECURITY_ANONYMOUS);
    let _channels = say_something(&server, &client);
    let error = identify(&server, &this).unwrap_err();
    assert!(error.is(ERROR_CANT_OPEN_ANONYMOUS), "{error}");
}

#[test]
fn everything_that_makes_a_client_unwelcome() {
    let this = this_program();
    assert!(is_served(&this));
    assert!(is_same_sign_in(&this, &this));
    let mut unwelcome = [this; 4];
    unwelcome[0].app_container = true;
    unwelcome[1].integrity = Integrity(Integrity::MEDIUM.0 - 1);
    unwelcome[2].user = Sid::ANONYMOUS;
    unwelcome[3].level = Level::Anonymous;
    for facts in unwelcome {
        assert!(!is_served(&facts), "{facts:?}");
    }
    let mut others = [this; 3];
    others[0].logon ^= 1;
    others[1].user = Sid::ANONYMOUS;
    others[2].session ^= 1;
    for facts in others {
        assert!(!is_same_sign_in(&this, &facts), "{facts:?}");
    }
}

#[test]
fn administrator_rights_need_all_three_signs() {
    let mut peer = Peer {
        process: ProcId { pid: 8, start: 1 },
        token: this_program(),
        is_administrator: true,
    };
    peer.token.elevated = true;
    peer.token.integrity = Integrity::HIGH;
    assert!(peer.has_administrator_rights());

    let mut normal = [peer; 3];
    normal[0].is_administrator = false;
    normal[1].token.elevated = false;
    normal[2].token.integrity = Integrity::MEDIUM;
    for peer in normal {
        assert!(!peer.has_administrator_rights(), "{peer:?}");
    }
}

const WAITS: &str = "TASKLUMEN_TEST_WAITS";

/// A program that runs until its input ends, which the next test starts. Alone it does nothing.
#[test]
#[ignore = "a part of other tests"]
fn a_program_that_waits() {
    if std::env::var_os(WAITS).is_some() {
        std::io::read_to_string(std::io::stdin()).unwrap();
    }
}

#[test]
fn a_client_is_ours_by_the_place_that_windows_names() {
    let folder = tempfile::tempdir().unwrap();
    // The folder for temporary files can have a short name, and Windows names the long one.
    let root = std::fs::canonicalize(folder.path()).unwrap();
    let root = root.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
    let place = |path: &str| Path::new(root).join(path);
    for path in [r"ours\app-9.9.9", r"theirs\app-9.9.9"] {
        std::fs::create_dir_all(place(path)).unwrap();
    }
    let program = place(r"ours\app-9.9.9\tl.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    // The very same file with a second name.
    std::fs::hard_link(&program, place(r"theirs\app-9.9.9\tl.exe")).unwrap();
    let junction = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .args([place("moved"), place("ours")])
        .output();
    assert!(junction.unwrap().status.success());

    let version = |folder: &str, install: &str| {
        let mut child = Command::new(place(folder).join(r"app-9.9.9\tl.exe"))
            .args([
                "win::server::tests::a_program_that_waits",
                "--exact",
                "--ignored",
            ])
            .env(WAITS, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let process = Process::open(child.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
        let version = version_of_client(&Install::at(place(install)), &process, &["tl.exe"]);
        child.kill().unwrap();
        child.wait().unwrap();
        version
    };
    let ours = Some(AppVersion::new("9.9.9").unwrap());
    assert_eq!(version("ours", "ours"), ours);
    // Somebody has moved the folder for programs away, and a junction leads there.
    assert_eq!(version("moved", "moved"), ours);
    assert_eq!(version("theirs", "ours"), None);
    assert_eq!(version("theirs", "moved"), None);
}

#[test]
fn nobody_else_can_have_the_name_before_us() {
    let (name, mut listener) = listener();
    let _first = listener.listen().unwrap();
    let mut second = Listener::new(&name, &instance_pipe(&this_program().user)).unwrap();
    assert!(second.listen().unwrap_err().is(ERROR_ACCESS_DENIED));
    // Who has it can create more.
    let more = listener.listen().unwrap();
    assert!(more.accept().unwrap_err().is(ERROR_IO_INCOMPLETE));
}

#[test]
fn a_client_that_has_gone_again_does_no_harm() {
    let (name, mut listener) = listener();
    for _ in 0..3 {
        let waiting = listener.listen().unwrap();
        drop(open(&name, SECURITY_IDENTIFICATION).unwrap());
        assert_eq!(wait_any(&[waiting.as_handle()], SOON), Ok(Some(0)));
        let mut channel = Channel::new(&waiting.accept().unwrap(), Side::Server).unwrap();
        assert_eq!(receive(&mut channel), Err(Ended::Closed));
    }
}

#[test]
fn frames_of_every_size_arrive_whole_and_in_order() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let (mut ours, mut theirs) = say_something(&server, &client);
    // Many short ones in one piece.
    let short = (2..400).map(|seq| encode(seq, &Request::GrantStatus).unwrap());
    theirs.send(short.flatten().collect()).unwrap();
    for seq in 2..400 {
        assert_eq!(receive(&mut ours).unwrap().seq, seq);
    }
    assert_eq!(ours.receive(), Ok(None));

    // One that is longer than what the pipe can hold.
    let long = Reply::Details(ProcDetails {
        id: ProcId { pid: 1, start: 2 },
        path: Some(Text::new(&"x".repeat(98_304))),
        command_line: None,
        user: None,
        elevated: None,
    });
    ours.send(encode(399, &long).unwrap()).unwrap();
    assert_eq!(ours.is_sending(), Ok(true));
    assert_eq!(receive(&mut theirs).unwrap().read(), Ok(long));
    assert_eq!(wait_any(&[ours.sent()], SOON), Ok(Some(0)));
    assert_eq!(ours.is_sending(), Ok(false));
}

#[test]
fn the_last_words_can_be_read_after_the_end() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let (mut ours, mut theirs) = say_something(&server, &client);
    ours.send(encode(1, &Reply::Ok).unwrap()).unwrap();
    assert_eq!(ours.is_sending(), Ok(false));
    drop((ours, server));
    assert_eq!(receive(&mut theirs).unwrap().read(), Ok(Reply::Ok));
    assert_eq!(receive(&mut theirs), Err(Ended::Closed));
    assert_eq!(theirs.send(vec![0]), Err(Ended::Closed));
}

#[test]
fn a_client_that_breaks_the_rules_is_noticed_for_good() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let (mut ours, mut theirs) = say_something(&server, &client);
    // Its number does not rise.
    let again = encode(1, &Request::GrantStatus).unwrap();
    theirs.send(again).unwrap();
    for _ in 0..2 {
        let wrong = Ended::Protocol(FrameError::Sequence);
        assert_eq!(receive(&mut ours), Err(wrong));
    }
}

#[test]
fn a_read_survives_the_thread_that_began_it() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let (mut ours, mut theirs) = say_something(&server, &client);
    let thread = std::thread::spawn(move || {
        assert_eq!(ours.receive(), Ok(None));
        ours
    });
    let mut ours = thread.join().unwrap();
    let request = encode(2, &Request::Unsubscribe).unwrap();
    theirs.send(request).unwrap();
    assert_eq!(receive(&mut ours).unwrap().read(), Ok(Request::Unsubscribe));
}

#[test]
fn somebody_who_does_not_read_can_be_left_behind() {
    let (server, client) = pair(SECURITY_IDENTIFICATION);
    let (mut ours, _theirs) = say_something(&server, &client);
    ours.send(vec![7; 1024 * 1024]).unwrap();
    assert_eq!(ours.is_sending(), Ok(true));
    assert!(ours.send(vec![7]).is_err());
    // This stops what is on its way, and it returns.
    drop(ours);
}
