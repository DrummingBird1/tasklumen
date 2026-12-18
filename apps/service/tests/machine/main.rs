//! The real service, registered in Windows and running as SYSTEM. These tests change the PC, so
//! they run on a disposable machine and nowhere else.
#![cfg(windows)]

mod tools;
mod win;

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::frame::encode;
use tasklumen_ipc::msg::{self, Error, GrantState, Hello, PROTO, Reply, Request, Role, Streams};
use tasklumen_ipc::names::{file, pipe};
use tasklumen_ipc::win::client::{Client, ClientError};
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::sd::{PIPE_SDDL, describe, instance_pipe};
use tasklumen_ipc::win::server::Listener;
use tasklumen_ipc::win::token::with_privilege;
use tools::{Fake, Installed, SOON, STOPPED, as_meant, connect, open, publish, published, user};
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::Security::Authorization::SE_KERNEL_OBJECT;
use windows::Win32::Security::SE_DEBUG_NAME;
use windows::Win32::System::Threading::{PROCESS_ACCESS_RIGHTS, PROCESS_TERMINATE};

/// What the tests below rely on. This can also be tried as a normal user.
#[test]
fn the_tools_of_these_tests_work() {
    let user = user();
    let access = "D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;0x120083;;;USER)S:(ML;;NWNRNX;;;ME)";
    let access = access.replace("USER", &user.to_string());
    let end = |access: &str| {
        let name = pipe::service(random::nonce().unwrap());
        let mut listener = Listener::new(&name, &format!("O:{user}{access}")).unwrap();
        (listener.listen().unwrap(), name)
    };
    let (_first, name) = end(&access);
    let found = describe(&open(&name).unwrap(), SE_KERNEL_OBJECT).unwrap();
    let wanted = tasklumen_ipc::win::sd::spelled(&access).unwrap();
    assert!(as_meant(&found).ends_with(&wanted), "{found}");

    let (_second, name) = end(&access);
    let low = win::with_trust(win::LOW, || open(&name).map(drop));
    assert_eq!(low, Err(ERROR_ACCESS_DENIED));
    win::with_trust(win::MEDIUM, || open(&name)).unwrap();

    let (_third, name) = end(&access);
    assert_eq!(win::add_an_end(&name), Err(ERROR_ACCESS_DENIED));
    let (_fourth, name) = end(&instance_pipe(&user));
    assert_eq!(win::add_an_end(&name), Ok(()));

    let usage = win::usage(&Process::current().unwrap());
    assert!(usage.handles > 10 && usage.bytes > 1 << 20, "{usage:?}");

    let fake = Fake::new(pipe::service(random::nonce().unwrap()));
    drop(open(&fake.name).unwrap());
    thread::sleep(Duration::from_millis(100));
    assert_eq!(fake.guests(), 1);
}

#[test]
#[ignore = "changes the PC"]
fn it_comes_when_it_is_needed_and_goes_by_itself() {
    let service = Installed::new();
    assert_eq!(service.number("STATE"), STOPPED);
    let client = connect(Role::Cli);
    let name = published().unwrap();
    let pipe = open(&name).unwrap();
    let access = describe(&pipe, SE_KERNEL_OBJECT).unwrap();
    assert_eq!(as_meant(&access), PIPE_SDDL);

    drop((client, pipe));
    let time = service.wait_until_stopped(Duration::from_secs(90));
    assert!(time > Duration::from_secs(50), "{time:?}");
    assert_eq!(service.number("WIN32_EXIT_CODE"), 0);
    assert_eq!(published(), None);
    // And back again, with another pipe.
    connect(Role::Cli);
    assert_ne!(published(), Some(name));
}

#[test]
#[ignore = "changes the PC"]
fn whoever_stops_it_stops_it_at_once() {
    let service = Installed::new();
    let mut client = connect(Role::Cli);
    // Somebody who never listens does not hold it up.
    let silent = open(&published().unwrap()).unwrap();
    service.tell_to_stop();
    let event = client.next_event(Some(SOON), None);
    assert_eq!(event, Ok(Some(msg::Event::Stopping)));
    service.wait_until_stopped(SOON);
    assert_eq!(service.number("WIN32_EXIT_CODE"), 0);
    assert_eq!(published(), None);
    drop(silent);
}

#[test]
#[ignore = "changes the PC"]
fn nobody_can_pose_as_the_service() {
    let service = Installed::new();
    // Somebody was here first, and has written down his own name.
    let early = Fake::new(pipe::service(random::nonce().unwrap()));
    publish(&early.name);
    connect(Role::Cli);
    let name = published().unwrap();
    assert_ne!(name, early.name);
    assert_eq!(early.guests(), 0);

    // Nobody else adds an end to the pipe, not even an administrator.
    assert_eq!(win::add_an_end(&name), Err(ERROR_ACCESS_DENIED));

    // Whoever comes to a foreign pipe leaves without a word.
    let fake = Fake::new(pipe::service(random::nonce().unwrap()));
    publish(&fake.name);
    let result = Client::connect(Role::Cli).map(drop);
    assert_eq!(result, Err(ClientError::NotTheService));
    assert_eq!(fake.guests(), 1);

    // After a crash the old name is free for everybody.
    publish(&name);
    let end = || Process::open(service.number("PID"), PROCESS_TERMINATE);
    let process = with_privilege(SE_DEBUG_NAME, end).unwrap();
    process.terminate(1).unwrap();
    assert_eq!(process.wait(Some(SOON)), Ok(true));
    let late = Fake::new(name);
    connect(Role::Cli);
    assert_ne!(published(), Some(late.name.clone()));
    // Somebody may have looked in, but nobody has said anything.
    late.guests();
}

#[test]
#[ignore = "changes the PC"]
fn only_normal_programs_of_this_pc_reach_the_pipe() {
    let _service = Installed::new();
    let _client = connect(Role::Cli);
    let name = published().unwrap();
    win::with_trust(win::MEDIUM, || open(&name)).unwrap();
    let low = win::with_trust(win::LOW, || open(&name).map(drop));
    assert_eq!(low, Err(ERROR_ACCESS_DENIED));
    // The way over the network, also if it leads back to this PC.
    for pc in ["localhost", "127.0.0.1"] {
        let remote = name.replacen(r"\\.\", &format!(r"\\{pc}\"), 1);
        assert_ne!(remote, name);
        assert!(open(&remote).is_err(), "{remote}");
    }
}

#[test]
#[ignore = "changes the PC"]
fn a_flood_leaves_nothing_behind() {
    let service = Installed::new();
    let mut client = connect(Role::Cli);
    let name = published().unwrap();
    let process = Process::open(service.number("PID"), PROCESS_ACCESS_RIGHTS(0)).unwrap();
    let mut storm = |time: Duration| {
        let began = Instant::now();
        let mut pipes = VecDeque::new();
        while began.elapsed() < time {
            for words in [&[][..], &[4, 0], &[0xff; 12]] {
                let mut pipe = open(&name).unwrap();
                // The service may have had enough already.
                let _ = pipe.write_all(words);
                pipes.push_back(pipe);
            }
            while pipes.len() > 20 {
                pipes.pop_front();
            }
            // Somebody who was there before is served as if nothing had happened.
            let asked = Instant::now();
            client.request(&Request::GrantStatus, SOON).unwrap();
            assert!(asked.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(50));
        }
        drop(pipes);
        thread::sleep(Duration::from_secs(4));
    };
    storm(Duration::from_secs(5));
    let before = win::usage(&process);
    storm(Duration::from_secs(30));
    let after = win::usage(&process);
    println!("{before:?}, then {after:?}");
    assert!(after.handles <= before.handles + 5);
    assert!(after.bytes < before.bytes + (20 << 20));
}

const MARK: &str = "a-word-that-nobody-else-may-see";

/// A program with this word on its command line. It waits for a line that never comes.
fn marked() -> Child {
    Command::new("cmd.exe")
        .args(["/d", "/c", "set /p line= & rem", MARK])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
#[ignore = "changes the PC"]
fn without_an_approval_there_are_only_numbers() {
    let service = Installed::new();
    connect(Role::Cli);
    let mut secret = marked();
    let process = Process::open(secret.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
    let id = process.id().unwrap();
    let hello = Request::Hello(Hello {
        proto: PROTO,
        role: Role::Cli,
        app_version: BStr::new("1.2.3").unwrap(),
    });
    let disk = Request::Subscribe {
        streams: Streams::DISK,
        interval_ms: 500,
    };
    let requests = [
        hello,
        Request::RequestGrant,
        Request::Details { proc: id },
        Request::Handles { proc: id, after: 0 },
        disk,
    ];
    let name = published().unwrap();
    let mut pipe = win::with_trust(win::MEDIUM, || open(&name)).unwrap();
    for (seq, request) in (1..).zip(&requests) {
        pipe.write_all(&encode(seq, request).unwrap()).unwrap();
    }
    // Time for some samples. Then everything that has arrived is read at once.
    thread::sleep(Duration::from_secs(3));
    service.tell_to_stop();
    let mut bytes = Vec::new();
    let _ = pipe.read_to_end(&mut bytes);
    let wide: Vec<u8> = MARK.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for word in [MARK.as_bytes(), &wide, b"cmd", b"c\0m\0d\0"] {
        let is_there = bytes.windows(word.len()).any(|part| part == word);
        assert!(!is_there, "{word:?} in {bytes:?}");
    }
    let refused = encode(3, &Reply::Err(Error::NeedGrant)).unwrap();
    assert!(bytes.windows(refused.len()).any(|part| part == refused));
    secret.kill().unwrap();
    secret.wait().unwrap();
}

const PLAYS_THE_APP: &str = "TASKLUMEN_TEST_PLAYS_THE_APP";

/// The app as it runs for a normal user, started by the test below. Alone it does nothing.
#[test]
#[ignore = "a part of other tests"]
fn the_app() {
    if std::env::var_os(PLAYS_THE_APP).is_none() {
        return;
    }
    win::with_trust(win::MEDIUM, || {
        let mut client = Client::connect(Role::Ui).unwrap();
        let answer = client.request(&Request::RequestGrant, SOON);
        match answer {
            Ok(Reply::GrantPending { request, .. }) => println!("\nrequest {request}"),
            other => println!("\nrequest {other:?}"),
        }
        let event = client.next_event(Some(SOON), None);
        println!("\nevent {event:?}");
        let this = Process::current().unwrap().id().unwrap();
        let details = client.request(&Request::Details { proc: this }, SOON);
        println!("\ndetails {details:?}");
    });
}

/// Starts a copy of this program as `path`, which says line by line what the service answers.
fn app(path: &Path) -> (Child, impl FnMut(&str) -> String + use<>) {
    fs::copy(std::env::current_exe().unwrap(), path).unwrap();
    let mut child = Command::new(path)
        .args(["the_app", "--exact", "--ignored", "--nocapture"])
        .env(PLAYS_THE_APP, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let next = move |word: &str| {
        let mut lines = lines.by_ref().map(Result::unwrap);
        let found = lines.find_map(|line| line.strip_prefix(word).map(str::to_owned));
        found.unwrap().trim().to_owned()
    };
    (child, next)
}

#[test]
#[ignore = "changes the PC"]
fn an_administrator_approves_the_installed_app_and_no_other() {
    let _service = Installed::new();
    let _client = connect(Role::Cli);
    let install = Install::of_this_pc().unwrap();
    let version = install.folder().join("app-9.9.9");
    fs::create_dir_all(&version).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();

    let (mut stranger, mut says) = app(&elsewhere.path().join(file::APP));
    let answer = says("request");
    assert!(answer.contains("ClientNotEligible"), "{answer}");
    stranger.kill().unwrap();
    stranger.wait().unwrap();

    let (mut ours, mut says) = app(&version.join(file::APP));
    let request = says("request").parse().unwrap();
    let mut approver = Client::connect(Role::Approver).unwrap();
    let target = approver.request(&Request::InspectGrant { request }, SOON);
    let process = Process::open(ours.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
    let expected = Reply::GrantTarget {
        client: process.id().unwrap(),
        session: process.session().unwrap(),
    };
    assert_eq!(target, Ok(expected));
    let approval = approver.request(&Request::Approve { request }, SOON);
    assert_eq!(approval, Ok(Reply::Ok));
    // The same user stands for himself, so the service needs his second program no longer.
    let end = approver.next_event(Some(SOON), None);
    assert_eq!(end, Err(ClientError::Closed));

    let event = says("event");
    let details = says("details");
    if event.contains(&format!("{:?}", GrantState::Active)) {
        assert!(details.contains("the_app"), "{details}");
    } else {
        // Nobody sits in front of this machine, so the approval waits for him.
        let paused = format!("{:?}", GrantState::PausedLocked);
        assert!(event.contains(&paused), "{event}");
        assert!(details.contains("NeedGrant"), "{details}");
    }
    ours.wait().unwrap();
    fs::remove_dir_all(&version).unwrap();
    // Only if nothing else is in it.
    let _ = fs::remove_dir(install.folder());
}
