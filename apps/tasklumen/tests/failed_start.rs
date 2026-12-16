//! Whoever asks for a task manager gets one, also when this program cannot open its window.
#![cfg(all(windows, feature = "fault-switches"))]

use std::{
    process::Command,
    time::{Duration, Instant},
};

/// Runs the app with a simulated fault. Returns how long it took to end.
///
/// With `--startup-bench` the app says that it would open Windows Task Manager instead of doing it.
fn start(fault: &str) -> Duration {
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_tasklumen"))
        .arg("--startup-bench")
        .env("TASKLUMEN_START", fault)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(10), "{text}");
    assert_eq!(
        text.matches("Windows Task Manager would open").count(),
        1,
        "{text}"
    );
    start.elapsed()
}

#[test]
fn a_start_that_fails_opens_windows_task_manager_at_once() {
    assert!(start("fails") < Duration::from_secs(5));
}

#[test]
fn a_start_that_panics_opens_windows_task_manager_at_once() {
    assert!(start("panics") < Duration::from_secs(5));
}

#[test]
fn a_start_that_hangs_ends_by_itself() {
    let time = start("hangs");
    assert!(
        time > Duration::from_secs(29) && time < Duration::from_secs(40),
        "{time:?}"
    );
}

#[test]
#[ignore = "opens the real Windows Task Manager and ends it again; CI runs this"]
fn windows_task_manager_really_opens() {
    let tool = |program: &str, arguments: &[&str]| {
        let output = Command::new(program).args(arguments).output().unwrap();
        String::from_utf8_lossy(&output.stdout).to_lowercase()
    };
    let is_open = || tool("tasklist", &["/fi", "imagename eq taskmgr.exe"]).contains("taskmgr.exe");
    assert!(!is_open(), "close it first");
    let status = Command::new(env!("CARGO_BIN_EXE_tasklumen"))
        .env("TASKLUMEN_START", "fails")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(10));
    let start = Instant::now();
    while !is_open() {
        assert!(start.elapsed() < Duration::from_secs(20), "it did not open");
        std::thread::sleep(Duration::from_millis(200));
    }
    tool("taskkill", &["/f", "/im", "taskmgr.exe"]);
}
