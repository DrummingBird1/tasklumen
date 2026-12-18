//! One type for each kind of thing that Windows wants back.

use super::error::{Context, Result, WinError};
use std::marker::PhantomData;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::{
    ERROR_INVALID_HANDLE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, RPC_E_CHANGED_MODE,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Services::{CloseServiceHandle, SC_HANDLE};

/// Closes the handle later. Null and -1 are errors: some functions return one, some the other.
///
/// # Safety
///
/// The handle must be open, to be closed with `CloseHandle`, and must belong to nobody else.
pub unsafe fn own(handle: HANDLE, what: &'static str) -> Result<OwnedHandle> {
    if handle.0.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(WinError::new(what, ERROR_INVALID_HANDLE));
    }
    // SAFETY: the caller hands over an open handle, and the two values that stand for "none" are
    // excluded.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// For a call to Windows. The result must not live longer than `handle`.
pub fn raw(handle: &impl AsHandle) -> HANDLE {
    HANDLE(handle.as_handle().as_raw_handle())
}

/// The service manager or a service.
#[derive(Debug)]
pub struct ScHandle(SC_HANDLE);

impl ScHandle {
    /// # Safety
    ///
    /// The handle must come from `OpenSCManagerW`, `OpenServiceW` or `CreateServiceW` and must
    /// belong to nobody else.
    pub unsafe fn own(handle: SC_HANDLE) -> Self {
        Self(handle)
    }

    pub fn raw(&self) -> SC_HANDLE {
        self.0
    }
}

impl Drop for ScHandle {
    fn drop(&mut self) {
        // SAFETY: `own` received a handle that is ours alone, and it is closed only here.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

// SAFETY: a handle to the service manager is a number for the whole process. Each function that
// takes it may be called from any thread.
unsafe impl Send for ScHandle {}
// SAFETY: as above, also for calls at the same time.
unsafe impl Sync for ScHandle {}

/// Memory that Windows allocated with `LocalAlloc`.
#[derive(Debug)]
pub struct LocalMem(*mut std::ffi::c_void);

impl LocalMem {
    /// # Safety
    ///
    /// The pointer must come from a function whose result is freed with `LocalFree`, and must
    /// belong to nobody else. It may be null.
    pub unsafe fn own(pointer: *mut std::ffi::c_void) -> Self {
        Self(pointer)
    }

    pub fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.0
    }
}

impl Drop for LocalMem {
    fn drop(&mut self) {
        // SAFETY: `own` received memory of `LocalAlloc` that is ours alone. Null is allowed.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0))) };
    }
}

/// Memory that Windows allocated with `CoTaskMemAlloc`.
#[derive(Debug)]
pub struct CoMem(*mut std::ffi::c_void);

impl CoMem {
    /// # Safety
    ///
    /// The pointer must come from a function whose result is freed with `CoTaskMemFree`, and must
    /// belong to nobody else. It may be null.
    pub unsafe fn own(pointer: *mut std::ffi::c_void) -> Self {
        Self(pointer)
    }

    pub fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.0
    }
}

impl Drop for CoMem {
    fn drop(&mut self) {
        // SAFETY: `own` received memory of `CoTaskMemAlloc` that is ours alone. Null is allowed.
        unsafe { CoTaskMemFree(Some(self.0)) };
    }
}

/// While this exists, its thread can use COM. It must come before every object of COM, so that it
/// goes after all of them.
#[derive(Debug)]
pub struct Com {
    began: bool,
    /// It must end on the thread where it began.
    _thread: PhantomData<*const ()>,
}

impl Com {
    /// For a few short calls. A thread that stays in here for longer must handle messages.
    pub fn new() -> Result<Self> {
        let kind = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
        // SAFETY: the first parameter must be empty, and `drop` ends what begins here.
        let result = unsafe { CoInitializeEx(None, kind) };
        // The thread has chosen the other kind of COM before. That works as well, and it goes on.
        let began = result != RPC_E_CHANGED_MODE;
        if began {
            result.ok().context("start COM")?;
        }
        Ok(Self {
            began,
            _thread: PhantomData,
        })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.began {
            // SAFETY: `new` was successful on this thread, and each call there has one here.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_values_that_stand_for_no_handle_are_errors() {
        for nothing in [HANDLE::default(), INVALID_HANDLE_VALUE] {
            // SAFETY: no handle is passed on, and that is what is tested.
            let error = unsafe { own(nothing, "a handle") }.unwrap_err();
            assert!(error.is(ERROR_INVALID_HANDLE));
        }
    }

    #[test]
    fn com_ends_only_where_it_began() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoGetApartmentType};

        fn works() -> bool {
            let (mut kind, mut more) = Default::default();
            // SAFETY: both numbers outlive the call.
            unsafe { CoGetApartmentType(&raw mut kind, &raw mut more) }.is_ok()
        }

        std::thread::spawn(|| {
            let outer = Com::new().unwrap();
            drop(Com::new().unwrap());
            assert!(outer.began && works());
        })
        .join()
        .unwrap();
        std::thread::spawn(|| {
            // SAFETY: the call has no conditions. The thread and what belongs to it end soon.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.unwrap();
            let guest = Com::new().unwrap();
            assert!(!guest.began);
            drop(guest);
            assert!(works());
            // SAFETY: this ends the call above.
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }
}
