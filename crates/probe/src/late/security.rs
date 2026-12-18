//! The Security Center. Windows Server does not have it, so the program must also start without it.

use super::Function;
use crate::win::OrWhy;
use std::{ffi::c_void, ptr::null_mut};
use tasklumen_core::model::Why;
use windows::{Win32::Foundation::HANDLE, core::HRESULT};

type Report = unsafe extern "system" fn(*mut c_void) -> u32;

/// Calls `report` with `context` when a program that protects the PC comes, goes or changes its
/// state.
///
/// # Safety
///
/// `report` can be called with `context` on any thread at any time from now on, also after
/// [`unwatch_security`].
pub(crate) unsafe fn watch_security(report: Report, context: *mut c_void) -> Result<HANDLE, Why> {
    type Register =
        unsafe extern "system" fn(*mut c_void, *mut HANDLE, Report, *mut c_void) -> HRESULT;
    // SAFETY: this is the type of the function.
    static REGISTER: Function<Register> =
        unsafe { Function::new("wscapi.dll", c"WscRegisterForChanges") };
    let register = REGISTER.get()?;
    let mut registration = HANDLE::default();
    // SAFETY: the first value has to be null, Windows writes one handle, and the caller promises
    // the rest.
    unsafe { register(null_mut(), &mut registration, report, context) }.or_why()?;
    Ok(registration)
}

/// # Safety
///
/// `registration` comes from [`watch_security`], and this is the only call for it.
pub(crate) unsafe fn unwatch_security(registration: HANDLE) {
    type Unregister = unsafe extern "system" fn(HANDLE) -> HRESULT;
    // SAFETY: this is the type of the function.
    static UNREGISTER: Function<Unregister> =
        unsafe { Function::new("wscapi.dll", c"WscUnRegisterChanges") };
    if let Ok(unregister) = UNREGISTER.get() {
        // SAFETY: the caller promises that the registration is valid.
        let ended = unsafe { unregister(registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}
