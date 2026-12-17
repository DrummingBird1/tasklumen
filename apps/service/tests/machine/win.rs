//! What these tests ask Windows for directly.

use std::io;
use std::os::windows::io::OwnedHandle;
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WIN32_ERROR};
use windows::Win32::Security::{
    CREATE_RESTRICTED_TOKEN_FLAGS, CreateRestrictedToken, CreateWellKnownSid,
    ImpersonateLoggedOnUser, PSID, RevertToSelf, SID_AND_ATTRIBUTES, SetTokenInformation,
    TOKEN_ADJUST_DEFAULT, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel, WELL_KNOWN_SID_TYPE, WinLowLabelSid, WinMediumLabelSid,
};
use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, OpenProcessToken,
};

/// Like a normal program.
pub(crate) const MEDIUM: WELL_KNOWN_SID_TYPE = WinMediumLabelSid;
/// Like a web page.
pub(crate) const LOW: WELL_KNOWN_SID_TYPE = WinLowLabelSid;

/// Does something as a program that Windows trusts only this much. Then the rights of an
/// administrator do not count for the service.
pub(crate) fn with_trust<T>(trust: WELL_KNOWN_SID_TYPE, act: impl FnOnce() -> T) -> T {
    let token = token(trust);
    // SAFETY: the token is open with the rights that this needs.
    unsafe { ImpersonateLoggedOnUser(raw(&token)) }.unwrap();
    let result = act();
    // SAFETY: the call has no conditions.
    unsafe { RevertToSelf() }.unwrap();
    result
}

/// A copy of our own with less trust.
fn token(trust: WELL_KNOWN_SID_TYPE) -> OwnedHandle {
    let what = "make a token";
    let rights = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT;
    let mut token = HANDLE::default();
    // SAFETY: the first argument stands for this process, and the handle outlives the call.
    unsafe { OpenProcessToken(GetCurrentProcess(), rights, &raw mut token) }.unwrap();
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let token = unsafe { own(token, what) }.unwrap();

    let mut copy = HANDLE::default();
    let nothing_less = CREATE_RESTRICTED_TOKEN_FLAGS(0);
    // SAFETY: the token is open, and the new handle outlives the call.
    unsafe { CreateRestrictedToken(raw(&token), nothing_less, None, None, None, &raw mut copy) }
        .unwrap();
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let copy = unsafe { own(copy, what) }.unwrap();

    // The longest SID has 68 bytes. It begins with numbers of 32 bits.
    let mut sid = [0_u32; 17];
    let mut length = size_of_val(&sid) as u32;
    let sid = PSID(sid.as_mut_ptr().cast());
    // SAFETY: the memory has this length, and outlives the call like the number.
    unsafe { CreateWellKnownSid(trust, None, Some(sid), &raw mut length) }.unwrap();
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid,
            Attributes: SE_GROUP_INTEGRITY as u32,
        },
    };
    // SAFETY: the token is open, and the structure and what it points to outlive the call.
    unsafe {
        SetTokenInformation(
            raw(&copy),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of_val(&label) as u32 + length,
        )
    }
    .unwrap();
    copy
}

/// What somebody can do who wants to play the owner of a pipe.
pub(crate) fn add_an_end(name: &str) -> Result<(), WIN32_ERROR> {
    let name = Wide::new(name).unwrap();
    let (access, kind, most) = (PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 64);
    // SAFETY: the name ends with a 0. Without a security descriptor Windows takes its own.
    let pipe = unsafe { CreateNamedPipeW(name.pcwstr(), access, kind, most, 0, 0, 0, None) };
    if pipe.is_invalid() {
        // SAFETY: the call has no conditions.
        return Err(unsafe { GetLastError() });
    }
    // SAFETY: the handle is new, and nobody else has it.
    unsafe { CloseHandle(pipe) }.unwrap();
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Usage {
    pub(crate) handles: u32,
    pub(crate) bytes: usize,
}

pub(crate) fn usage(process: &Process) -> Usage {
    let mut handles = 0;
    // SAFETY: the process is open, and the number outlives the call.
    unsafe { GetProcessHandleCount(raw(process), &raw mut handles) }.unwrap();
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of_val(&memory) as u32;
    // SAFETY: the process is open, and the structure, which has this size, outlives the call.
    unsafe { K32GetProcessMemoryInfo(raw(process), &raw mut memory, size) }.unwrap();
    Usage {
        handles,
        bytes: memory.PagefileUsage,
    }
}

/// What Windows said, if it was Windows that said something.
pub(crate) fn code_of(error: &io::Error) -> WIN32_ERROR {
    WIN32_ERROR(error.raw_os_error().unwrap().cast_unsigned())
}
