//! Where the files of the user lie (`contracts.md` 10): in `%LOCALAPPDATA%\Tasklumen`, or beside a
//! portable copy if Windows lets it write there.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use tasklumen_ipc::{
    names::{PRODUCT, file},
    win::folders,
};

/// The folder for the files that this copy writes for its user. `None`: Windows did not say where
/// programs keep their data. It is chosen once; a portable copy writes a file to find out, so do
/// not ask before the start is settled.
pub(crate) fn folder() -> Option<PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(choose).clone()
}

fn choose() -> Option<PathBuf> {
    #[cfg(feature = "fault-switches")]
    if let Some(folder) = crate::faults::data() {
        return Some(folder);
    }
    let program = std::env::current_exe().ok();
    let beside = program.as_deref().and_then(portable_folder);
    if let Some(beside) = beside.filter(|folder| can_write(folder)) {
        return Some(beside);
    }
    folders::local_app_data()
        .ok()
        .map(|folder| folder.join(PRODUCT))
}

/// The folder of the program, if it is a portable copy.
fn portable_folder(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    folder
        .join(file::PORTABLE)
        .is_file()
        .then(|| folder.to_owned())
}

/// Whether a new file can be made here. On a drive that is read-only it cannot.
fn can_write(folder: &Path) -> bool {
    let test = folder.join(format!("tasklumen-{}.tmp", std::process::id()));
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&test);
    let can = made.is_ok();
    drop(made);
    if can {
        let _ = fs::remove_file(&test);
    }
    can
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_copy_with_the_marker_keeps_its_files_beside_itself() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join(file::APP);
        assert_eq!(portable_folder(&program), None);
        fs::write(folder.path().join(file::PORTABLE), b"").unwrap();
        assert_eq!(portable_folder(&program).as_deref(), Some(folder.path()));
        assert!(can_write(folder.path()));
        // The test leaves nothing behind.
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert!(!can_write(&folder.path().join("missing")));
    }
}
