//! Texts for Windows: UTF-16 with a 0 at the end.

use super::error::{Result, WinError};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::Win32::Foundation::ERROR_INVALID_NAME;
use windows::core::{PCWSTR, PWSTR};

/// A text with a 0 at the end and no other one. A 0 inside would hide the rest from Windows, but
/// not from a check that we made before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wide(Vec<u16>);

impl Wide {
    pub fn new(text: impl AsRef<OsStr>) -> Result<Self> {
        let mut units: Vec<u16> = text.as_ref().encode_wide().collect();
        if units.contains(&0) {
            return Err(WinError::new("a text with a 0 in it", ERROR_INVALID_NAME));
        }
        units.push(0);
        Ok(Self(units))
    }

    /// Valid while `self` is.
    pub fn pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }

    /// For the functions that want to write into their input, such as `CreateProcessW`. They only
    /// change it for a moment.
    pub fn pwstr(&mut self) -> PWSTR {
        PWSTR(self.0.as_mut_ptr())
    }

    /// With the 0 at the end.
    pub fn units(&self) -> &[u16] {
        &self.0
    }
}

/// A text that Windows has written into our memory: up to the first 0, or all of it.
pub fn from_units(units: &[u16]) -> OsString {
    let text = units.split(|unit| *unit == 0).next().unwrap_or_default();
    OsString::from_wide(text)
}

/// Copies a text of Windows. Null gives an empty one.
///
/// # Safety
///
/// The pointer must be null or lead to a text that ends with a 0.
pub unsafe fn from_pwstr(text: PWSTR) -> OsString {
    if text.is_null() {
        return OsString::new();
    }
    // SAFETY: not null, so the caller promises a text that ends with a 0.
    OsString::from_wide(unsafe { text.as_wide() })
}

/// The command line of a new program. It is put together so that the program finds exactly the
/// arguments that were given here, with the rules of Microsoft's C runtime, which Rust follows too.
#[derive(Clone, Debug)]
pub struct CommandLine(Vec<u16>);

impl CommandLine {
    /// The program itself, always in quotes. A path with a quote does not exist in Windows.
    pub fn new(program: impl AsRef<OsStr>) -> Result<Self> {
        let program: Vec<u16> = program.as_ref().encode_wide().collect();
        if program.contains(&QUOTE) {
            return Err(WinError::new(
                "a path with a quote in it",
                ERROR_INVALID_NAME,
            ));
        }
        Ok(Self([&[QUOTE], program.as_slice(), &[QUOTE]].concat()))
    }

    /// For `ShellExecuteExW`, which gets the program beside this and puts both together.
    pub fn without_program() -> Self {
        Self(Vec::new())
    }

    pub fn arg(mut self, argument: impl AsRef<OsStr>) -> Self {
        self.0.push(SPACE);
        let argument: Vec<u16> = argument.as_ref().encode_wide().collect();
        let special = [SPACE, u16::from(b'\t'), QUOTE];
        if !argument.is_empty() && !argument.iter().any(|unit| special.contains(unit)) {
            self.0.extend(argument);
            return self;
        }
        self.0.push(QUOTE);
        // Backslashes count only before a quote. There each needs a second one.
        let mut backslashes = 0_usize;
        for unit in argument {
            if unit == QUOTE {
                self.0.extend(std::iter::repeat_n(
                    BACKSLASH,
                    backslashes.saturating_add(1),
                ));
            }
            backslashes = if unit == BACKSLASH {
                backslashes.saturating_add(1)
            } else {
                0
            };
            self.0.push(unit);
        }
        self.0.extend(std::iter::repeat_n(BACKSLASH, backslashes));
        self.0.push(QUOTE);
        self
    }

    pub fn finish(self) -> Result<Wide> {
        Wide::new(OsString::from_wide(&self.0))
    }
}

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::handle::LocalMem;
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    #[test]
    fn a_text_ends_where_windows_sees_its_end() {
        assert_eq!(Wide::new("ab").unwrap().units(), [0x61, 0x62, 0]);
        assert_eq!(Wide::new("").unwrap().units(), [0]);
        assert!(Wide::new("a\0b").is_err());
        assert_eq!(from_units(&[0x61, 0, 0x62]), "a");
        assert_eq!(from_units(&[0x61]), "a");
        assert_eq!(from_units(&[]), "");
        let mut text = Wide::new("שלום").unwrap();
        // SAFETY: the text ends with a 0 and lives until the end of the test.
        assert_eq!(unsafe { from_pwstr(text.pwstr()) }, "שלום");
        // SAFETY: null is allowed.
        assert_eq!(unsafe { from_pwstr(PWSTR::null()) }, "");
    }

    #[test]
    fn a_program_gets_exactly_the_arguments_that_were_meant() {
        let arguments = [
            "",
            "a",
            "a b",
            r"C:\Program Files\x\",
            r"a\\b",
            r#"""#,
            r#"a\"b c"#,
            r#"\\" \\"#,
            "tab\there",
            "שלום 🦀",
            "--tasklumen-selftest=00",
            "&|<>^%PATH%",
        ];
        let line = CommandLine::new(r"C:\Program Files\Tasklumen\x.exe").unwrap();
        let line = arguments.iter().fold(line, CommandLine::arg);
        let line = line.finish().unwrap();

        let mut count = 0;
        // SAFETY: the command line ends with a 0, and `count` outlives the call.
        let parsed = unsafe { CommandLineToArgvW(line.pcwstr(), &raw mut count) };
        // SAFETY: the function's result is freed with `LocalFree`, and nobody else has it.
        let memory = unsafe { LocalMem::own(parsed.cast()) };
        assert!(!memory.as_ptr().is_null());
        let count = usize::try_from(count).unwrap();
        // SAFETY: the function returned `count` pointers to texts, and they live as long as
        // `memory`.
        let parsed = unsafe { std::slice::from_raw_parts(parsed, count) };
        // SAFETY: each of them ends with a 0.
        let parsed: Vec<OsString> = parsed
            .iter()
            .map(|text| unsafe { from_pwstr(*text) })
            .collect();
        assert_eq!(parsed[0], r"C:\Program Files\Tasklumen\x.exe");
        assert_eq!(parsed[1..], arguments);

        assert!(CommandLine::new(r#"C:\a" --inbox"#).is_err());
        let hidden = CommandLine::new("a").unwrap().arg("b\0c");
        assert!(hidden.finish().is_err());
    }
}
