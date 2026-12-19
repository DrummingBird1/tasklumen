use super::LocalActions;
use crate::win::{Process, own_process, system_folder};
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use tasklumen_core::model::{Actions as _, ProcId, Refused};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, GetPriorityClass, GetProcessInformation, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, ProcessPowerThrottling,
};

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

/// The priority class and whether Windows saves power on the process.
fn eco_of(id: ProcId) -> (u32, bool) {
    let process = Process::open_same(id, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    // SAFETY: the handle is open with the right to read this.
    let class = unsafe { GetPriorityClass(process.raw()) };
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: windows::Win32::System::Threading::PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    // SAFETY: the handle is open, and Windows writes one value of exactly this size.
    unsafe {
        GetProcessInformation(
            process.raw(),
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .unwrap();
    let throttled = state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0;
    (class, throttled)
}

#[test]
fn efficiency_mode_saves_power_and_lowers_the_priority_until_it_is_turned_off() {
    let (mut child, id) = waiting();
    LocalActions.efficiency(id, true).unwrap();
    assert_eq!(eco_of(id), (IDLE_PRIORITY_CLASS.0, true));
    LocalActions.efficiency(id, false).unwrap();
    assert_eq!(eco_of(id), (NORMAL_PRIORITY_CLASS.0, false));
    // Another process with the same number is left alone.
    let other = ProcId {
        start: id.start + 1,
        ..id
    };
    assert!(LocalActions.efficiency(other, true).is_err());
    LocalActions.end(id).unwrap();
    child.wait().unwrap();
    assert_eq!(LocalActions.efficiency(id, true), Err(Refused::Ended));
}

#[test]
fn only_a_whole_path_of_a_file_that_is_there_is_shown() {
    // Nothing here opens File Explorer: each path is refused before it would.
    for path in [
        r"explorer.exe",
        r"C:\Windows\no such file.exe",
        r"C:\Windows",
        r#"C:\Windows\explorer.exe" /root,"C:\"#,
    ] {
        assert_eq!(
            LocalActions.show_file(path),
            Err(Refused::NotFound),
            "{path}"
        );
    }
}
