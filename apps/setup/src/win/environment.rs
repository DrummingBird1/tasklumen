//! The environment of this process.
//!
//! Whoever starts a program chooses its environment, and Windows itself looks there: the Start menu
//! of all users, for one, is below `%ProgramData%`. So a setup that works for the whole PC goes on
//! with the environment that Windows has without a user.

use std::env;
use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::ERROR_PATH_NOT_FOUND;
use windows::Win32::System::Environment::{
    CreateEnvironmentBlock, DestroyEnvironmentBlock, SetEnvironmentVariableW,
};
use windows::core::PCWSTR;

const WHAT: &str = "take the environment of Windows";

/// Afterwards nothing in the environment comes from a user. It must be called before Windows is
/// asked for a folder, because it remembers what it has answered.
pub fn forget_the_user() -> Result<()> {
    let folder = system32()?;
    let windows = folder.parent();
    let drive = windows.and_then(|windows| windows.components().next());
    let (Some(windows), Some(drive)) = (windows, drive) else {
        return Err(WinError::new(WHAT, ERROR_PATH_NOT_FOUND));
    };
    // Windows takes these two from the old environment, and most of the others follow from them.
    set("SystemRoot".as_ref(), Some(windows.as_os_str()))?;
    set("SystemDrive".as_ref(), Some(drive.as_os_str()))?;

    let of_windows = of_windows()?;
    for (name, value) in &of_windows {
        set(name, Some(value))?;
    }
    for (name, _) in env::vars_os() {
        if !of_windows
            .iter()
            .any(|(one, _)| one.eq_ignore_ascii_case(&name))
        {
            set(&name, None)?;
        }
    }
    Ok(())
}

/// What a program gets that Windows starts before anybody has signed in.
fn of_windows() -> Result<Vec<(OsString, OsString)>> {
    struct Block(*mut c_void);
    impl Drop for Block {
        fn drop(&mut self) {
            // SAFETY: `CreateEnvironmentBlock` has made it, and nobody else has it.
            let _ = unsafe { DestroyEnvironmentBlock(self.0) };
        }
    }

    let mut block = Block(std::ptr::null_mut());
    // SAFETY: the pointer outlives the call. Without a token there are no variables of a user.
    unsafe { CreateEnvironmentBlock(&raw mut block.0, None, false) }.context(WHAT)?;
    let mut variables = Vec::new();
    let mut next = PCWSTR(block.0.cast::<u16>().cast_const());
    loop {
        // SAFETY: each text in the block ends with a 0, and the block still lives.
        let text = unsafe { next.as_wide() };
        if text.is_empty() {
            return Ok(variables);
        }
        let mut parts = text.splitn(2, |unit| *unit == u16::from(b'='));
        if let (Some(name @ [_, ..]), Some(value)) = (parts.next(), parts.next()) {
            variables.push((OsString::from_wide(name), OsString::from_wide(value)));
        }
        // SAFETY: behind the 0 of this text comes the next one, or the 0 that ends the block.
        next = PCWSTR(unsafe { next.0.add(text.len()).add(1) });
    }
}

/// `None`: there is no such variable any more.
fn set(name: &OsStr, value: Option<&OsStr>) -> Result<()> {
    let name = Wide::new(name)?;
    let value = value.map(Wide::new).transpose()?;
    let value = value.as_ref().map_or(PCWSTR::null(), Wide::pcwstr);
    // SAFETY: both texts end with a 0 and outlive the call. Null removes the variable.
    unsafe { SetEnvironmentVariableW(name.pcwstr(), value) }.context(WHAT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tasklumen_ipc::win::folders::common_start_menu;
    use tasklumen_ipc::win::testing::child;

    #[test]
    fn nobody_else_says_where_the_start_menu_is() {
        let test = "win::environment::tests::nobody_else_says_where_the_start_menu_is";
        if let Some(end) = child(test) {
            assert!(end.success());
            return;
        }
        let data = PathBuf::from(env::var_os("ProgramData").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let wrong = folder.path().as_os_str();
        for name in [
            "ALLUSERSPROFILE",
            "Path",
            "ProgramData",
            "SystemDrive",
            "SystemRoot",
            "TASKLUMEN_TEST",
            "windir",
        ] {
            set(name.as_ref(), Some(wrong)).unwrap();
        }
        forget_the_user().unwrap();
        assert_eq!(env::var_os("TASKLUMEN_TEST"), None);
        let wrong = wrong.to_str().unwrap();
        for (name, value) in env::vars_os() {
            let value = value.to_string_lossy();
            assert!(!value.contains(wrong), "{name:?} is {value}");
        }
        assert_eq!(
            common_start_menu().unwrap(),
            data.join(r"Microsoft\Windows\Start Menu\Programs")
        );
    }
}
