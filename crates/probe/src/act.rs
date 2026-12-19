//! What the window does to other programs after a click of the user (`system.md` 10.2). It runs
//! with the rights of the user, so Windows refuses what belongs to others or to Windows itself.

use crate::win::{Process, desktop::Window, own_process, refused, windows_folder};
use std::{os::windows::process::CommandExt as _, path::Path, process::Command};
use tasklumen_core::model::{Actions, ProcId, Refused};
use windows::Win32::{
    Foundation::{LPARAM, WAIT_OBJECT_0, WPARAM},
    System::Threading::{
        IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        PROCESS_SET_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, ProcessPowerThrottling,
        SetPriorityClass, SetProcessInformation, TerminateProcess, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
};

/// The actions on this PC.
#[derive(Debug, Default)]
pub struct LocalActions;

impl Actions for LocalActions {
    fn ask_to_close(&self, ids: &[ProcId]) -> Result<(), Refused> {
        let own = own_process().ok();
        // Only processes that are still the same ones: a number can belong to another by now.
        // The open handles keep their numbers from going to another process until the end.
        let open: Vec<(u32, Process)> = ids
            .iter()
            .filter(|id| Some(**id) != own)
            .filter_map(|id| Some((id.pid, Process::open_same(*id, Default::default()).ok()?)))
            .collect();
        let alive: Vec<u32> = open.iter().map(|(pid, _)| *pid).collect();
        if alive.is_empty() {
            return Err(Refused::Ended);
        }
        let windows = Window::all().map_err(|_| Refused::Failed(0))?;
        let mut asked = false;
        for window in windows {
            let flags = window.flags();
            if window.pid().is_some_and(|pid| alive.contains(&pid))
                && window.is_shown()
                && !flags.owned
                && !flags.tool
            {
                // SAFETY: a window that is gone makes the call fail, nothing else.
                asked |=
                    unsafe { PostMessageW(Some(window.raw()), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                        .is_ok();
            }
        }
        if asked {
            Ok(())
        } else {
            Err(Refused::NotFound)
        }
    }

    fn end(&self, id: ProcId) -> Result<(), Refused> {
        if own_process().ok() == Some(id) {
            return Err(Refused::AccessDenied);
        }
        let process = Process::open_same(id, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)
            .map_err(|error| refused(&error))?;
        // Someone may still hold an ended one open. Windows then says "access denied".
        // SAFETY: the handle is open and may be waited for; nothing is waited.
        if unsafe { WaitForSingleObject(process.raw(), 0) } == WAIT_OBJECT_0 {
            return Err(Refused::Ended);
        }
        // Windows stops when such a process ends.
        if process.is_critical().unwrap_or(true) {
            return Err(Refused::AccessDenied);
        }
        // SAFETY: the handle is open and has the right to end the process.
        unsafe { TerminateProcess(process.raw(), 1) }.map_err(|error| refused(&error))
    }

    fn efficiency(&self, id: ProcId, on: bool) -> Result<(), Refused> {
        let process = Process::open_same(id, PROCESS_SET_INFORMATION | PROCESS_SYNCHRONIZE)
            .map_err(|error| refused(&error))?;
        // SAFETY: the handle is open and may be waited for; nothing is waited.
        if unsafe { WaitForSingleObject(process.raw(), 0) } == WAIT_OBJECT_0 {
            return Err(Refused::Ended);
        }
        if process.is_critical().unwrap_or(true) {
            return Err(Refused::AccessDenied);
        }
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if on {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };
        // SAFETY: the handle is open with the right to change the process; Windows reads one
        // value of exactly the size that is given, while the call lasts.
        unsafe {
            SetProcessInformation(
                process.raw(),
                ProcessPowerThrottling,
                (&raw const state).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
        .map_err(|error| refused(&error))?;
        let class = if on {
            IDLE_PRIORITY_CLASS
        } else {
            NORMAL_PRIORITY_CLASS
        };
        // SAFETY: the handle is open with the right to change the process.
        unsafe { SetPriorityClass(process.raw(), class) }.map_err(|error| refused(&error))
    }

    fn show_file(&self, path: &str) -> Result<(), Refused> {
        // Only a whole path of a file that is there. A name cannot hold a quotation mark, so the
        // path cannot leave the quotes around it.
        let file = Path::new(path);
        if !file.is_absolute() || path.contains('"') || !file.is_file() {
            return Err(Refused::NotFound);
        }
        Command::new(Path::new(windows_folder()).join("explorer.exe"))
            .raw_arg(format!("/select,\"{path}\""))
            .spawn()
            .map(drop)
            .map_err(|error| Refused::Failed(error.raw_os_error().unwrap_or(0) as u32))
    }
}

#[cfg(test)]
mod tests;
