//! What a program gives up at its start, so that a mistake in it or a foreign library does less.
//! The linker does its part before that: see `tools/build`.

use super::error::{Context, Result, WinError};
use std::ffi::c_void;
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows::Win32::System::Memory::{HeapEnableTerminationOnCorruption, HeapSetInformation};
use windows::Win32::System::Threading::{
    PROCESS_MITIGATION_POLICY, ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy,
    ProcessImageLoadPolicy, ProcessRedirectionTrustPolicy, ProcessStrictHandleCheckPolicy,
    ProcessSystemCallDisablePolicy, SetProcessMitigationPolicy,
};

/// The first line of every program that can run with administrator rights. From now on Windows
/// loads libraries only from System32, and a damaged heap ends the program at once.
///
/// After an error a program with high rights ends. The launcher goes on, because then Windows Task
/// Manager must still open.
pub fn at_start() -> Result<()> {
    // SAFETY: the call has no conditions.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .context("load libraries only from System32")?;
    // SAFETY: this question needs neither a heap nor data.
    unsafe { HeapSetInformation(None, HeapEnableTerminationOnCorruption, None, 0) }
        .context("end the program when its heap is damaged")
}

/// A program with administrator rights never goes on after a panic, also where a loop catches
/// panics of its work, and also in a build whose profile unwinds (`quick`, `release`): the hook runs
/// before anything is unwound. Not for the launcher, which must still open Windows Task Manager, and
/// not in a test, which wants to see its panics.
pub fn abort_on_panic() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        std::process::abort();
    }));
}

type Policy = (PROCESS_MITIGATION_POLICY, u32, &'static str);

/// Each number is the flags of the policy, of which the structures of Windows consist.
const ALWAYS: [Policy; 4] = [
    // ProhibitDynamicCode.
    (ProcessDynamicCodePolicy, 1, "forbid new code"),
    // RaiseExceptionOnInvalidHandleReference and HandleExceptionsPermanentlyEnabled.
    (
        ProcessStrictHandleCheckPolicy,
        3,
        "end after a wrong handle",
    ),
    // DisableExtensionPoints.
    (ProcessExtensionPointDisablePolicy, 1, "forbid extensions"),
    // NoRemoteImages, NoLowMandatoryLabelImages and PreferSystem32Images.
    (ProcessImageLoadPolicy, 7, "forbid foreign libraries"),
];

/// EnforceRedirectionTrust: links that a normal user has made lead nowhere. Windows 10 may not
/// have it.
const IF_THERE: Policy = (
    ProcessRedirectionTrustPolicy,
    1,
    "ignore the links of users",
);

/// The second line of the service, of setup and of the program that asks for approval. No code can
/// be created, nobody can bring a library of his own, and the use of a handle that is not open
/// ends the program. It cannot be undone.
///
/// A program that this one starts as its own child gets the rules about libraries and links too.
/// One that is started with the shell of the user as its parent does not.
///
/// Returns what this Windows does not have. That is for the log only.
pub fn forbid_foreign_code() -> Result<Vec<WinError>> {
    ALWAYS.into_iter().try_for_each(set)?;
    Ok(set(IF_THERE).err().into_iter().collect())
}

/// For a program that never shows a window, and only before it has used anything of the window
/// system. Some libraries of Windows use it without need and fail then.
pub fn forbid_windows() -> Result<()> {
    // DisallowWin32kSystemCalls.
    set((ProcessSystemCallDisablePolicy, 1, "forbid windows"))
}

fn set((policy, flags, what): Policy) -> Result<()> {
    // SAFETY: the structure of each of these policies is one number of 32 bits, and it outlives
    // the call.
    unsafe {
        SetProcessMitigationPolicy(
            policy,
            (&raw const flags).cast::<c_void>(),
            size_of::<u32>(),
        )
    }
    .context(what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::event::Event;
    use crate::win::handle::raw;
    use crate::win::testing;
    use windows::Win32::Foundation::ERROR_DYNAMIC_CODE_BLOCKED;
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetProcessMitigationPolicy, SetEvent,
    };

    fn flags(policy: PROCESS_MITIGATION_POLICY) -> u32 {
        let mut flags = 0_u32;
        // SAFETY: the structure of each of these policies is one number of 32 bits, and it
        // outlives the call.
        unsafe {
            GetProcessMitigationPolicy(
                GetCurrentProcess(),
                policy,
                (&raw mut flags).cast(),
                size_of::<u32>(),
            )
        }
        .unwrap();
        flags
    }

    #[test]
    fn foreign_code_stays_out() {
        let this = "win::harden::tests::foreign_code_stays_out";
        if let Some(end) = testing::child(this) {
            assert!(end.success());
            return;
        }
        at_start().unwrap();
        let missing = forbid_foreign_code().unwrap();
        for (policy, expected, what) in ALWAYS {
            assert_eq!(flags(policy), expected, "{what}");
        }
        if missing.is_empty() {
            assert_eq!(flags(IF_THERE.0), 1);
        }
        // SAFETY: without an address Windows chooses one. The memory is not used.
        let code =
            unsafe { VirtualAlloc(None, 1, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(WinError::last("new code").is(ERROR_DYNAMIC_CODE_BLOCKED));
        assert!(code.is_null());
        // What our programs need still works.
        crate::win::random::nonce().unwrap();
        crate::win::folders::program_files().unwrap();
        std::thread::spawn(|| ()).join().unwrap();
    }

    #[test]
    fn a_wrong_handle_ends_the_program() {
        let this = "win::harden::tests::a_wrong_handle_ends_the_program";
        let Some(end) = testing::child(this) else {
            forbid_foreign_code().unwrap();
            // Used after it was closed. Sooner or later that would be something foreign.
            let event = Event::unnamed().unwrap();
            let number = raw(&event);
            drop(event);
            // SAFETY: in this process only the test runs, so nobody has got the number again.
            let _ = unsafe { SetEvent(number) };
            return;
        };
        assert_eq!(end.code(), Some(0xc000_0008_u32.cast_signed()));
    }

    #[test]
    fn a_program_without_windows_still_works() {
        let this = "win::harden::tests::a_program_without_windows_still_works";
        if let Some(end) = testing::child(this) {
            assert!(end.success());
            return;
        }
        at_start().unwrap();
        forbid_windows().unwrap();
        assert_eq!(flags(ProcessSystemCallDisablePolicy), 1);
        crate::win::random::nonce().unwrap();
        crate::win::token::Token::of_this_process()
            .unwrap()
            .facts()
            .unwrap();
    }
}
