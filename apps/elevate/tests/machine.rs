//! The finished program. Windows starts it only for an administrator, so this runs on a disposable
//! machine and nowhere else.
#![cfg(windows)]

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::win::testing;

/// How it ends. It must do so by itself: nobody could answer a message.
fn run(words: &[&str]) -> Option<i32> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tasklumen-elevate"))
        .args(words)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let began = Instant::now();
    while child.try_wait().unwrap().is_none() && began.elapsed() < Duration::from_secs(30) {
        thread::sleep(Duration::from_millis(20));
    }
    // If it has ended, this changes nothing.
    let _ = child.kill();
    let end = child.wait().unwrap();
    assert!(began.elapsed() < Duration::from_secs(30), "{words:?}");
    end.code()
}

#[test]
#[ignore = "changes the PC"]
fn it_approves_nothing_that_nobody_has_asked_for() {
    testing::only_on_a_disposable_machine();
    assert_eq!(run(&["--selfcheck"]), Some(0));
    assert_eq!(run(&[]), Some(1));
    assert_eq!(run(&["--approve"]), Some(1));
    // With and without the service, nobody waits for this one.
    let request = "00112233445566778899aabbccddeeff";
    assert_eq!(run(&["--approve", request]), Some(1));
}
