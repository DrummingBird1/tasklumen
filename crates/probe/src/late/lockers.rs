//! The Restart Manager, which installers ask for the programs that use a file.

use super::Function;
use crate::win::{OrWhy, RestartSession, text, wide};
use std::ptr::null;
use tasklumen_core::model::{ProcId, Why};
use windows::{
    Win32::{
        Foundation::{ERROR_MORE_DATA, WIN32_ERROR},
        System::RestartManager::{
            CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RM_UNIQUE_PROCESS, RmService,
        },
    },
    core::PCWSTR,
};

/// A program that uses the file.
#[derive(Clone, Debug)]
pub(crate) struct User {
    pub(crate) proc: ProcId,
    /// The name of the service for people, if it is one.
    pub(crate) service: Option<String>,
}

/// Who uses this file. It does not work for folders, and somebody can be missing who has more
/// rights.
pub(crate) fn users_of(path: &str) -> Result<Vec<User>, Why> {
    type Start = unsafe extern "system" fn(*mut u32, u32, *mut u16) -> u32;
    type Register = unsafe extern "system" fn(
        u32,
        u32,
        *const PCWSTR,
        u32,
        *const RM_UNIQUE_PROCESS,
        u32,
        *const PCWSTR,
    ) -> u32;
    type List =
        unsafe extern "system" fn(u32, *mut u32, *mut u32, *mut RM_PROCESS_INFO, *mut u32) -> u32;
    const LIBRARY: &str = "rstrtmgr.dll";
    /// Programs can come between two tries.
    const TRIES: usize = 5;
    // SAFETY: this is the type of the function.
    static START: Function<Start> = unsafe { Function::new(LIBRARY, c"RmStartSession") };
    // SAFETY: as above.
    static REGISTER: Function<Register> = unsafe { Function::new(LIBRARY, c"RmRegisterResources") };
    // SAFETY: as above.
    static LIST: Function<List> = unsafe { Function::new(LIBRARY, c"RmGetList") };
    let (start, register, list) = (START.get()?, REGISTER.get()?, LIST.get()?);

    let mut session = 0;
    let mut key = [0_u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: Windows writes one number, and a key for which there is room with its zero.
    let started = unsafe { start(&mut session, 0, key.as_mut_ptr()) };
    WIN32_ERROR(started).or_why()?;
    // SAFETY: the session is open and belongs to nobody yet.
    let session = unsafe { RestartSession::own(session) };
    let path = wide(path);
    let files = [PCWSTR(path.as_ptr())];
    // SAFETY: the session is open. There is one path, which ends with a zero.
    let registered = unsafe { register(session.raw(), 1, files.as_ptr(), 0, null(), 0, null()) };
    WIN32_ERROR(registered).or_why()?;

    let mut room = vec![RM_PROCESS_INFO::default(); 16];
    for _ in 0..TRIES {
        let [mut needed, mut reasons] = [0; 2];
        let mut count = room.len() as u32;
        // SAFETY: the session is open. Windows writes no more than `count` entries, for which there
        // is room, and three numbers.
        let asked = unsafe {
            list(
                session.raw(),
                &mut needed,
                &mut count,
                room.as_mut_ptr(),
                &mut reasons,
            )
        };
        if asked == ERROR_MORE_DATA.0 {
            let more = needed.saturating_add(8).min(10_000);
            room.resize(more as usize, RM_PROCESS_INFO::default());
            continue;
        }
        WIN32_ERROR(asked).or_why()?;
        return Ok(room.iter().take(count as usize).map(user).collect());
    }
    Err(Why::SourceFailed)
}

fn user(info: &RM_PROCESS_INFO) -> User {
    let start = info.Process.ProcessStartTime;
    User {
        proc: ProcId {
            pid: info.Process.dwProcessId,
            start: u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime),
        },
        // For a service, this is its long name.
        service: (info.ApplicationType == RmService).then(|| text(&info.strAppName)),
    }
}
