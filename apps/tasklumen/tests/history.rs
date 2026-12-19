//! The history: the one Tasklumen keeps it in a file of the user and writes the rest when Windows
//! ends the program (`contracts.md` 10 and C49). A measurement keeps none.
#![cfg(all(windows, feature = "fault-switches"))]

use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime};
use tasklumen_core::history::{HistoryRead, TimeRange};
use tasklumen_history::SqliteReader;
use tasklumen_ipc::instance::{AppReply, AppRequest};
use tasklumen_ipc::win::instance::{Found, Running, find_at};

/// The app with an entry and a folder of its own, so that it never meets the Tasklumen or the
/// history of the user.
fn app(name: &str, data: &Path, words: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tasklumen"));
    command
        .args(words)
        .env("TASKLUMEN_INSTANCE", name)
        .env("TASKLUMEN_DATA", data);
    command
}

/// Ends the app also when the test fails.
struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

/// The running one, once it answers.
fn answering(name: &str) -> Running {
    let start = Instant::now();
    loop {
        if let Ok(Found::Running(running)) = find_at(name)
            && let Ok(AppReply::Status(_)) =
                running.ask(&AppRequest::Status, Duration::from_secs(2))
        {
            return running;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "it does not answer"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

#[test]
#[ignore = "opens a window; CI runs this"]
fn windows_ends_the_app_and_its_history_is_in_the_file() {
    let data = tempfile::tempdir().unwrap();
    let name = format!(r"Local\Tasklumen.Test.History.{}", std::process::id());
    let began = now();
    let mut first = Ends(app(&name, data.path(), &[]).spawn().unwrap());
    let running = answering(&name);
    // The store writes every minute; the test ends before that. Two parts of 10 seconds are whole.
    std::thread::sleep(Duration::from_secs(25));
    let file = data.path().join("history.db");
    assert!(file.is_file(), "the file opens once the start is settled");

    // As at a sign-out: whatever is still in memory is written before the process ends.
    assert!(running.close(Duration::from_secs(10)).unwrap());
    assert_eq!(first.0.wait().unwrap().code(), Some(0));
    let reader = SqliteReader::open(&file).unwrap();
    let until = reader.recorded_until().expect("data in the file");
    assert!(until > began && until <= now(), "{until}, began {began}");
    let runs = reader.runs(TimeRange::last(Duration::from_secs(3600), now() + 60));
    assert_eq!(runs.len(), 1, "{runs:?}");
}

#[test]
#[ignore = "opens a window; CI runs this"]
fn a_measurement_keeps_no_history() {
    let data = tempfile::tempdir().unwrap();
    let name = format!(r"Local\Tasklumen.Test.Bench.{}", std::process::id());
    let bench = app(&name, data.path(), &["--startup-bench"])
        .output()
        .unwrap();
    assert!(bench.status.success(), "{bench:?}");
    assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
}
