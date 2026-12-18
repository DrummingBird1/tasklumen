//! Stopping all threads of a process for a while, as Resource Monitor does. Windows has no documented
//! function for it, so it is looked up when it is needed.

use super::Function;
use crate::win::why;
use std::os::windows::io::{AsRawHandle, BorrowedHandle};
use tasklumen_core::model::Why;
use windows::Win32::Foundation::{HANDLE, NTSTATUS};

type Call = unsafe extern "system" fn(HANDLE) -> NTSTATUS;

// SAFETY: this is the type of both functions.
static SUSPEND: Function<Call> = unsafe { Function::new("ntdll.dll", c"NtSuspendProcess") };
// SAFETY: as above.
static RESUME: Function<Call> = unsafe { Function::new("ntdll.dll", c"NtResumeProcess") };

/// Whether this version of Windows has both.
pub(crate) fn exists() -> bool {
    SUSPEND.get().is_ok() && RESUME.get().is_ok()
}

/// `process` needs `PROCESS_SUSPEND_RESUME`.
pub(crate) fn suspend(process: BorrowedHandle<'_>) -> Result<(), Why> {
    call(&SUSPEND, process)
}

pub(crate) fn resume(process: BorrowedHandle<'_>) -> Result<(), Why> {
    call(&RESUME, process)
}

fn call(function: &Function<Call>, process: BorrowedHandle<'_>) -> Result<(), Why> {
    let function = function.get()?;
    // SAFETY: the handle is open while it is borrowed, and the function only reads it.
    let status = unsafe { function(HANDLE(process.as_raw_handle())) };
    status.ok().map_err(|error| why(&error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::system_folder;
    use std::os::windows::io::AsHandle;
    use std::process::{Command, Stdio};

    #[test]
    fn a_process_is_stopped_and_goes_on() {
        assert!(exists());
        let mut child = Command::new(format!(r"{}\more.com", system_folder()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert_eq!(suspend(child.as_handle()), Ok(()));
        assert_eq!(resume(child.as_handle()), Ok(()));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
