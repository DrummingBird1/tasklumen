//! The finished program, as scripts and other programs start it. Nothing here changes the PC, and
//! no window opens.
#![cfg(windows)]

use std::process::{Command, Stdio};
use tasklumen_ipc::names::exit;
use tasklumen_ipc::win::token::Token;

/// What it returns, and what it writes for a script.
fn setup(line: &str) -> (u32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_tasklumen-setup"))
        .args(line.split(' '))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.stdout.is_empty(), "{line}");
    let code = output.status.code().unwrap();
    (
        code.cast_unsigned(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn it_finds_nothing_wrong_with_itself() {
    assert_eq!(setup("--selfcheck"), (exit::OK, String::new()));
}

#[test]
fn a_script_learns_what_is_wrong_with_its_line() {
    for (line, reason) in [
        ("--silent", "--silent needs --machine or --user\n"),
        ("uninstal --silent", "unknown command\n"),
        ("apply --silent", "something is missing after apply\n"),
        // Only the program that people download has files in it.
        ("--silent --user", "this setup program contains no files\n"),
    ] {
        assert_eq!(
            setup(line),
            (exit::FAILED_AND_UNDONE, reason.to_owned()),
            "{line}"
        );
    }
}

#[test]
fn without_administrator_rights_nothing_begins() {
    if Token::of_this_process().unwrap().facts().unwrap().elevated {
        // It would really do all this.
        return;
    }
    let reason = "this needs administrator rights\n";
    for line in [
        "uninstall --silent",
        "repair --silent",
        "replace --on --silent",
        "replace --off --silent",
        r"apply --package C:\missing.pkg --silent",
        // Only another setup starts this, so it never asks.
        "register",
    ] {
        assert_eq!(
            setup(line),
            (exit::NEEDS_ADMINISTRATOR, reason.to_owned()),
            "{line}"
        );
    }
}
