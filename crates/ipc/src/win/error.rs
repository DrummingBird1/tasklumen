//! What went wrong, and at which step.

use std::fmt;
use windows::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, WIN32_ERROR};

/// A step that Windows refused or could not do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinError {
    /// What we wanted, in a few English words, for the log and for `tl doctor`.
    pub what: &'static str,
    /// The error code of Windows. If it is larger than 65,535, it is an `HRESULT`.
    pub code: u32,
}

pub type Result<T> = std::result::Result<T, WinError>;

impl WinError {
    pub const fn new(what: &'static str, code: WIN32_ERROR) -> Self {
        Self { what, code: code.0 }
    }

    /// From `GetLastError`. Only directly after the call that failed.
    pub fn last(what: &'static str) -> Self {
        Self::new(what, WIN32_ERROR::from_thread())
    }

    /// For a function that has a signature and no body yet.
    #[doc(hidden)]
    pub const fn not_implemented(what: &'static str) -> Self {
        Self::new(what, ERROR_CALL_NOT_IMPLEMENTED)
    }

    pub const fn is(self, code: WIN32_ERROR) -> bool {
        self.code == code.0
    }

    /// The text of Windows, in the language of Windows.
    pub fn message(self) -> String {
        std::io::Error::from_raw_os_error(self.code.cast_signed()).to_string()
    }
}

impl fmt::Display for WinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code > 0xffff {
            write!(f, "{}: error {:#010x}", self.what, self.code)
        } else {
            write!(f, "{}: error {}", self.what, self.code)
        }
    }
}

impl std::error::Error for WinError {}

/// Adds to an error of Windows what we wanted.
pub trait Context<T> {
    fn context(self, what: &'static str) -> Result<T>;
}

impl<T> Context<T> for windows::core::Result<T> {
    fn context(self, what: &'static str) -> Result<T> {
        self.map_err(|error| {
            let win32 = WIN32_ERROR::from_error(&error).map(|code| code.0);
            let code = win32.unwrap_or(error.code().0.cast_unsigned());
            WinError { what, code }
        })
    }
}

impl Context<()> for WIN32_ERROR {
    fn context(self, what: &'static str) -> Result<()> {
        if self.is_ok() {
            Ok(())
        } else {
            Err(WinError::new(what, self))
        }
    }
}

impl<T> Context<T> for std::io::Result<T> {
    fn context(self, what: &'static str) -> Result<T> {
        self.map_err(|error| WinError {
            what,
            // An error that did not come from Windows, such as an unexpected end of a file.
            code: error.raw_os_error().map_or(
                windows::Win32::Foundation::ERROR_INVALID_DATA.0,
                i32::cast_unsigned,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_NOINTERFACE, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND};

    #[test]
    fn the_code_of_windows_survives_every_way() {
        let denied = WinError::new("a", ERROR_ACCESS_DENIED);
        let wrapped: windows::core::Result<()> = Err(ERROR_ACCESS_DENIED.into());
        assert_eq!(wrapped.context("a"), Err(denied));
        assert_eq!(ERROR_ACCESS_DENIED.context("a"), Err(denied));
        assert_eq!(WIN32_ERROR(0).context("a"), Ok(()));
        let missing = std::fs::read(r"C:\this folder does not exist\x").context("a");
        let code = missing.unwrap_err().code;
        assert!(code == ERROR_FILE_NOT_FOUND.0 || code == 3, "{code}");

        let com: windows::core::Result<()> = Err(E_NOINTERFACE.into());
        let com = com.context("a").unwrap_err();
        assert_eq!(com.to_string(), "a: error 0x80004002");
        assert_eq!(denied.to_string(), "a: error 5");
        assert!(!denied.message().is_empty());
    }
}
