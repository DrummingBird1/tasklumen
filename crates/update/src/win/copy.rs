//! What kind of copy the files in a folder are. Each copy has one updater: setup updates the one in
//! Program Files, Scoop those that it has installed, and the app a portable or a per-user copy.
//! With two of them an old version would come back one day.

use super::disk::exists;
use std::path::Path;
use tasklumen_ipc::names::file::PORTABLE;
use tasklumen_ipc::win::error::Result;

/// What the app shows in a copy of Scoop instead of an update.
pub const SCOOP_COMMAND: &str = "scoop update tasklumen";

/// Whether Scoop has installed the copy in this folder. Then the app must not change it.
///
/// Scoop writes two files beside a program. Their names were more common words once, so both must
/// be there.
pub fn is_from_scoop(folder: &Path) -> Result<bool> {
    let there = |name| exists(&folder.join(name));
    Ok(there("scoop-install.json")? || (there("install.json")? && there("manifest.json")?))
}

/// Whether the copy in this folder is portable: it keeps its data beside the program and leaves no
/// traces in Windows. One that Scoop has installed can be portable too.
pub fn is_portable(folder: &Path) -> Result<bool> {
    exists(&folder.join(PORTABLE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_files_beside_the_program_tell_the_kind() {
        for (names, scoop, portable) in [
            (&["tasklumen.exe"][..], false, false),
            (&["tasklumen.portable"], false, true),
            (&["scoop-install.json", "scoop-manifest.json"], true, false),
            (&["install.json", "manifest.json"], true, false),
            (&["scoop-install.json", "tasklumen.portable"], true, true),
            // Of something else that the user has unpacked into the same folder.
            (&["install.json", "tasklumen.portable"], false, true),
            (&["manifest.json"], false, false),
        ] {
            let folder = tempfile::tempdir().unwrap();
            for name in names {
                fs::write(folder.path().join(name), "").unwrap();
            }
            let found = (is_from_scoop(folder.path()), is_portable(folder.path()));
            assert_eq!(found, (Ok(scoop), Ok(portable)), "{names:?}");
        }
    }

    #[test]
    fn without_an_answer_nobody_guesses() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing");
        assert!(is_from_scoop(&missing).is_err());
        assert!(is_portable(&missing).is_err());
    }
}
