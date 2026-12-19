//! One Tasklumen per user: a second start brings the window of the first one to the front and
//! ends, and the launcher hears when the window is there (`contracts.md` 11).
#![cfg(all(windows, feature = "fault-switches"))]

use std::process::{Child, Command};
use std::time::{Duration, Instant};
use tasklumen_ipc::instance::{AppReply, AppRequest, AppStatus, Surface};
use tasklumen_ipc::names::object;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::instance::{Found, Running, find_at};
use tasklumen_ipc::win::random;

/// The app with an entry of its own, so that it never meets the Tasklumen of the user.
fn app(name: &str, words: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tasklumen"));
    command.args(words).env("TASKLUMEN_INSTANCE", name);
    command
}

/// Ends the first app also when the test fails.
struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn status(running: &Running) -> Option<AppStatus> {
    match running.ask(&AppRequest::Status, Duration::from_secs(2)) {
        Ok(AppReply::Status(status)) => Some(status),
        _ => None,
    }
}

/// The running one, once it answers.
fn answering(name: &str) -> (Running, AppStatus) {
    let start = Instant::now();
    loop {
        if let Ok(Found::Running(running)) = find_at(name)
            && let Some(status) = status(&running)
        {
            return (running, status);
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "it does not answer"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The event for which a launcher waits, and its nonce.
fn launcher() -> (Event, String) {
    let nonce = random::nonce().unwrap();
    let event = Event::create(&object::ready(nonce)).unwrap().event;
    (event, nonce.to_string())
}

#[test]
#[ignore = "opens a window; CI runs this"]
fn there_is_one_tasklumen_and_a_second_start_shows_it() {
    let name = format!(r"Local\Tasklumen.Test.{}", std::process::id());
    // As the launcher starts it from the Start menu.
    let (ready, nonce) = launcher();
    let mut first = Ends(app(&name, &["--ready", &nonce]).spawn().unwrap());
    assert!(
        ready.wait(Duration::from_secs(30)).unwrap(),
        "no word to the launcher"
    );
    let (running, status) = answering(&name);
    assert_eq!(status.version.as_str(), env!("CARGO_PKG_VERSION"));
    assert!(status.proves_itself(None), "{status:?}");
    assert_eq!(status.surface, Surface::Visible);

    // From a shortcut to the app itself: it ends once the first window is there.
    let begin = Instant::now();
    let second = app(&name, &["--page", "processes"]).status().unwrap();
    assert_eq!(second.code(), Some(0));
    assert!(
        begin.elapsed() < Duration::from_secs(5),
        "{:?}",
        begin.elapsed()
    );
    // From the launcher: the first one tells the launcher.
    let (ready, nonce) = launcher();
    let third = app(&name, &["--ready", &nonce]).status().unwrap();
    assert_eq!(third.code(), Some(0));
    assert!(ready.wait(Duration::from_secs(5)).unwrap());
    // For the tray: nothing to do, because there is one.
    assert_eq!(app(&name, &["--tray"]).status().unwrap().code(), Some(0));
    assert_eq!(answering(&name).0.info, running.info);

    // Setup closes it the way Windows does when the user signs out.
    assert!(running.close(Duration::from_secs(10)).unwrap());
    assert_eq!(first.0.wait().unwrap().code(), Some(0));
}
