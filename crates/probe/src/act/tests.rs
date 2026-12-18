use super::LocalActions;
use crate::win::{Process, own_process, system_folder};
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use tasklumen_core::model::{Actions as _, ProcId, Refused};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION};

/// A program of this test that waits half a minute and has no window.
fn waiting() -> (Child, ProcId) {
    let child = Command::new(std::path::Path::new(system_folder()).join("ping.exe"))
        .args(["-n", "30", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let start = Process::open(child.id(), PROCESS_QUERY_LIMITED_INFORMATION)
        .and_then(|process| process.start())
        .unwrap();
    let id = ProcId {
        pid: child.id(),
        start,
    };
    (child, id)
}

#[test]
fn a_process_of_the_user_ends_and_only_that_one() {
    let (mut child, id) = waiting();
    // The same number with another start is another process.
    let other = ProcId {
        start: id.start + 1,
        ..id
    };
    assert!(LocalActions.end(other).is_err());
    assert!(child.try_wait().unwrap().is_none());

    LocalActions.end(id).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert_eq!(LocalActions.end(id), Err(Refused::Ended));
}

#[test]
fn tasklumen_never_ends_itself_and_a_program_without_a_window_is_not_asked() {
    assert_eq!(
        LocalActions.end(own_process().unwrap()),
        Err(Refused::AccessDenied)
    );
    let (mut child, id) = waiting();
    assert_eq!(LocalActions.ask_to_close(&[id]), Err(Refused::NotFound));
    assert!(child.try_wait().unwrap().is_none());
    LocalActions.end(id).unwrap();
    child.wait().unwrap();
}
