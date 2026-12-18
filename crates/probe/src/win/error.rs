//! From an error of Windows to a reason for the user.

use std::cell::Cell;
use tasklumen_core::model::{Refused, Why};
use windows::{
    Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_BAD_PATHNAME, ERROR_CALL_NOT_IMPLEMENTED,
        ERROR_ELEVATION_REQUIRED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_DRIVE,
        ERROR_INVALID_FUNCTION, ERROR_INVALID_NAME, ERROR_MOD_NOT_FOUND, ERROR_NOT_READY,
        ERROR_NOT_SUPPORTED, ERROR_PATH_NOT_FOUND, ERROR_PRIVILEGE_NOT_HELD, ERROR_PROC_NOT_FOUND,
        ERROR_SERVICE_DOES_NOT_EXIST, NTSTATUS, STATUS_ACCESS_DENIED, STATUS_INVALID_INFO_CLASS,
        STATUS_NOT_IMPLEMENTED, STATUS_NOT_SUPPORTED, STATUS_PRIVILEGE_NOT_HELD, WIN32_ERROR,
    },
    core::{BOOL, Error, HRESULT},
};

const REFUSED: [HRESULT; 5] = [
    ERROR_ACCESS_DENIED.to_hresult(),
    ERROR_ELEVATION_REQUIRED.to_hresult(),
    ERROR_PRIVILEGE_NOT_HELD.to_hresult(),
    STATUS_ACCESS_DENIED.to_hresult(),
    STATUS_PRIVILEGE_NOT_HELD.to_hresult(),
];

const UNKNOWN_HERE: [HRESULT; 8] = [
    ERROR_CALL_NOT_IMPLEMENTED.to_hresult(),
    ERROR_INVALID_FUNCTION.to_hresult(),
    ERROR_MOD_NOT_FOUND.to_hresult(),
    ERROR_NOT_SUPPORTED.to_hresult(),
    ERROR_PROC_NOT_FOUND.to_hresult(),
    STATUS_INVALID_INFO_CLASS.to_hresult(),
    STATUS_NOT_IMPLEMENTED.to_hresult(),
    STATUS_NOT_SUPPORTED.to_hresult(),
];

thread_local! {
    static NUMBER: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The reason that fits this error. Its number is kept for `tl doctor`, see [`take_error_number`].
pub(crate) fn why(error: &Error) -> Why {
    let code = error.code();
    NUMBER.set(Some(code.0.cast_unsigned()));
    if REFUSED.contains(&code) {
        Why::AccessDenied
    } else if UNKNOWN_HERE.contains(&code) {
        Why::NotSupported
    } else {
        Why::SourceFailed
    }
}

/// The number of the last error that [`why`] saw on this thread. The next call gives nothing.
pub(crate) fn take_error_number() -> Option<u32> {
    NUMBER.take()
}

/// The same for somebody who waits for an answer.
pub(crate) fn refused(error: &Error) -> Refused {
    const MISSING: [HRESULT; 5] = [
        ERROR_SERVICE_DOES_NOT_EXIST.to_hresult(),
        ERROR_FILE_NOT_FOUND.to_hresult(),
        ERROR_PATH_NOT_FOUND.to_hresult(),
        ERROR_INVALID_DRIVE.to_hresult(),
        ERROR_NOT_READY.to_hresult(),
    ];
    let code = error.code();
    if REFUSED.contains(&code) {
        Refused::AccessDenied
    } else if MISSING.contains(&code) {
        Refused::NotFound
    } else if [ERROR_INVALID_NAME, ERROR_BAD_PATHNAME]
        .iter()
        .any(|no| code == no.to_hresult())
    {
        Refused::NotAPath
    } else {
        Refused::Failed(code.0.cast_unsigned())
    }
}

/// For `?` after a call into Windows.
pub(crate) trait OrWhy<T> {
    fn or_why(self) -> Result<T, Why>;
}

impl<T> OrWhy<T> for windows::core::Result<T> {
    fn or_why(self) -> Result<T, Why> {
        self.map_err(|error| why(&error))
    }
}

/// For functions that return the number of the error. Some of them return it as a bare `u32`, so
/// that it needs [`WIN32_ERROR`] around it.
impl OrWhy<()> for WIN32_ERROR {
    fn or_why(self) -> Result<(), Why> {
        self.ok().or_why()
    }
}

impl OrWhy<()> for NTSTATUS {
    fn or_why(self) -> Result<(), Why> {
        self.ok().or_why()
    }
}

impl OrWhy<()> for HRESULT {
    fn or_why(self) -> Result<(), Why> {
        self.ok().or_why()
    }
}

/// The number is what Windows noted for the calling thread, so nothing may come between the call
/// and this.
impl OrWhy<()> for BOOL {
    fn or_why(self) -> Result<(), Why> {
        self.ok().or_why()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_OUTOFMEMORY, ERROR_GEN_FAILURE, S_FALSE, STATUS_SUCCESS};

    #[test]
    fn both_kinds_of_numbers_lead_to_the_same_reason() {
        let win32 = |error: WIN32_ERROR| why(&error.into());
        let nt = |status: NTSTATUS| why(&status.into());
        assert_eq!(win32(ERROR_ACCESS_DENIED), Why::AccessDenied);
        assert_eq!(nt(STATUS_ACCESS_DENIED), Why::AccessDenied);
        assert_eq!(win32(ERROR_NOT_SUPPORTED), Why::NotSupported);
        assert_eq!(nt(STATUS_INVALID_INFO_CLASS), Why::NotSupported);
        assert_eq!(win32(ERROR_GEN_FAILURE), Why::SourceFailed);
        assert_eq!(take_error_number(), Some(0x8007_001F));
        assert_eq!(take_error_number(), None);
    }

    #[test]
    fn a_returned_number_keeps_its_value() {
        assert_eq!(WIN32_ERROR(0).or_why(), Ok(()));
        assert_eq!(STATUS_SUCCESS.or_why(), Ok(()));
        // Success with a remark.
        assert_eq!(S_FALSE.or_why(), Ok(()));
        assert_eq!(take_error_number(), None);

        assert_eq!(E_OUTOFMEMORY.or_why(), Err(Why::SourceFailed));
        assert_eq!(take_error_number(), Some(0x8007_000E));
        // The performance counters have numbers of their own, which must not be cut off.
        assert_eq!(WIN32_ERROR(0xC000_0BB8).or_why(), Err(Why::SourceFailed));
        assert_eq!(take_error_number(), Some(0xC000_0BB8));
    }
}
