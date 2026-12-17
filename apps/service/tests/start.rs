//! The finished program, started like any other one.
#![cfg(windows)]

use std::process::{Command, Output};

fn run(words: &[&str]) -> Output {
    let program = env!("CARGO_BIN_EXE_tasklumen-service");
    Command::new(program).args(words).output().unwrap()
}

#[test]
fn by_hand_it_only_says_what_it_is() {
    let output = run(&[]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.starts_with("This program is a service."), "{text}");
}

#[test]
fn it_passes_its_own_check_in_silence() {
    let output = run(&["--selfcheck"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}
