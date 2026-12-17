//! The folders of Windows. They are asked for and never guessed, and no environment variable
//! counts, because the one who starts a program chooses its environment.

use super::error::{Context, Result, WinError};
use super::handle::CoMem;
use super::wide::{from_pwstr, from_units};
use std::path::PathBuf;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_Programs,
    KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::GUID;

/// `C:\Windows\System32` on most PCs. This does not load the library of the shell, as the
/// functions below do.
pub fn system32() -> Result<PathBuf> {
    let what = "find the folder System32";
    let mut path = [0_u16; 260];
    // SAFETY: the call writes only into the buffer. It returns 0 after an error, and the length
    // that it needs if the buffer is too short.
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    if length == 0 || length >= path.len() {
        return Err(WinError::last(what));
    }
    Ok(PathBuf::from(from_units(&path)))
}

/// The folder for programs of the whole PC, `C:\Program Files` on most PCs.
pub fn program_files() -> Result<PathBuf> {
    known(&FOLDERID_ProgramFiles)
}

/// The folder for the data of programs, of the user of this process.
pub fn local_app_data() -> Result<PathBuf> {
    known(&FOLDERID_LocalAppData)
}

/// The start menu of the user of this process.
pub fn start_menu() -> Result<PathBuf> {
    known(&FOLDERID_Programs)
}

/// The start menu that all users of the PC have in common.
pub fn common_start_menu() -> Result<PathBuf> {
    known(&FOLDERID_CommonPrograms)
}

fn known(folder: &GUID) -> Result<PathBuf> {
    // SAFETY: the number of the folder outlives the call.
    let path =
        unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }.context("find a folder")?;
    // SAFETY: the function's result is freed with `CoTaskMemFree`, and nobody else has it.
    let _memory = unsafe { CoMem::own(path.0.cast()) };
    // SAFETY: the function has returned a text with a 0 at the end, and `_memory` still lives.
    Ok(PathBuf::from(unsafe { from_pwstr(path) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_exists() {
        assert!(system32().unwrap().join("ntdll.dll").is_file());
        for folder in [
            program_files(),
            local_app_data(),
            start_menu(),
            common_start_menu(),
        ] {
            let folder = folder.unwrap();
            assert!(folder.is_absolute() && folder.is_dir(), "{folder:?}");
        }
        // Not the one for 32-bit programs.
        assert!(!program_files().unwrap().ends_with("Program Files (x86)"));
    }
}
