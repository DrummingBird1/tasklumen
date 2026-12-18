//! What has to be known about this PC before processes can be put together into apps.

use crate::win::{own_process, session_of, windows_folder};
use std::{env, sync::Arc};
use tasklumen_core::derive::Facts;
use windows::core::Result;

pub(crate) fn facts() -> Result<Facts> {
    let own = own_process()?;
    Ok(Facts {
        own,
        session: session_of(own.pid)?,
        system_root: windows_folder().into(),
        shared_folders: shared_folders(|name| env::var(name).ok()),
    })
}

/// Variables of the environment, and what lies in their folders.
const PLACES: &[(&str, &[&str])] = &[
    ("SystemDrive", &[r"\"]),
    ("SystemRoot", &["", r"\System32", r"\SysWOW64"]),
    ("ProgramFiles", &["", r"\Common Files"]),
    ("ProgramFiles(x86)", &["", r"\Common Files"]),
    ("ProgramFiles(Arm)", &["", r"\Common Files"]),
    ("ProgramW6432", &["", r"\Common Files"]),
    ("ProgramData", &[""]),
    ("PUBLIC", &["", r"\Desktop", r"\Documents", r"\Downloads"]),
    (
        "USERPROFILE",
        &["", r"\Desktop", r"\Documents", r"\Downloads"],
    ),
    ("OneDrive", &["", r"\Desktop", r"\Documents"]),
    ("APPDATA", &[""]),
    ("LOCALAPPDATA", &["", r"\Programs"]),
    ("TEMP", &[""]),
];

/// The environment is enough for this. To ask Windows for each folder takes longer, and the first
/// snapshot waits for it. A desktop that was moved somewhere else is not found.
fn shared_folders(variable: impl Fn(&str) -> Option<String>) -> Vec<Arc<str>> {
    let mut folders: Vec<Arc<str>> = Vec::new();
    for (name, below) in PLACES {
        let Some(folder) = variable(name) else {
            continue;
        };
        let folder = folder.trim_end_matches('\\');
        if folder.is_empty() {
            continue;
        }
        for below in *below {
            let folder: Arc<str> = format!("{folder}{below}").into();
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folders_that_programs_share_come_from_the_environment() {
        let folders = shared_folders(|name| {
            let folder = match name {
                "SystemDrive" => "C:",
                "ProgramFiles" | "ProgramW6432" => r"C:\Program Files",
                "USERPROFILE" => r"D:\Me\",
                "TEMP" => "",
                _ => return None,
            };
            Some(folder.into())
        });
        let expected = [
            r"C:\",
            r"C:\Program Files",
            r"C:\Program Files\Common Files",
            r"D:\Me",
            r"D:\Me\Desktop",
            r"D:\Me\Documents",
            r"D:\Me\Downloads",
        ];
        assert!(
            folders.iter().map(AsRef::as_ref).eq(expected),
            "{folders:?}"
        );
    }

    #[test]
    fn this_pc_is_known() {
        let facts = facts().unwrap();
        assert_eq!(facts.own.pid, std::process::id());
        let has = |folder: &str| {
            facts
                .shared_folders
                .iter()
                .any(|shared| **shared == *folder)
        };
        assert!(has(&env::var("ProgramFiles").unwrap()));
        assert!(!facts.system_root.is_empty());
    }
}
