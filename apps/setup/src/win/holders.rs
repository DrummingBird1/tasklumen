//! Which programs have a file open, so that the user can close them.

use std::path::Path;
use tasklumen_ipc::win::error::{Context, Result};
use tasklumen_ipc::win::wide::{Wide, from_units};
use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::core::PWSTR;

/// More than anybody wants to read.
const MOST: usize = 5;

/// Their names as the user knows them, each one once. Empty if nobody knows: this is only for a
/// message.
pub fn of(path: &Path) -> Vec<String> {
    let mut names = find(path).unwrap_or_default();
    names.sort();
    names.dedup();
    names.truncate(MOST);
    names
}

/// The Restart Manager of Windows only answers here. It closes nothing unless somebody asks for it.
struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: `find` has begun this session, and it ends only here.
        let _ = unsafe { RmEndSession(self.0) };
    }
}

fn find(path: &Path) -> Result<Vec<String>> {
    let what = "ask who has a file open";
    let path = Wide::new(path)?;
    let mut number = 0;
    // Windows writes the name of the session here. Nobody else needs it.
    let mut key = [0_u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the number outlives the call, and the name has the length that Windows prescribes.
    unsafe { RmStartSession(&raw mut number, None, PWSTR(key.as_mut_ptr())) }.context(what)?;
    let session = Session(number);
    // SAFETY: the path ends with a 0 and outlives the call.
    unsafe { RmRegisterResources(session.0, Some(&[path.pcwstr()]), None, None) }.context(what)?;

    let mut list = vec![RM_PROCESS_INFO::default(); 8];
    // Programs come and go between two calls.
    for _ in 0..5 {
        let (mut needed, mut reasons) = (0, 0);
        let mut count = u32::try_from(list.len()).unwrap_or(u32::MAX);
        // SAFETY: the list has as many entries as the number says, and all of them outlive the
        // call.
        let result = unsafe {
            RmGetList(
                session.0,
                &raw mut needed,
                &raw mut count,
                Some(list.as_mut_ptr()),
                &raw mut reasons,
            )
        };
        if result == ERROR_MORE_DATA {
            list = vec![RM_PROCESS_INFO::default(); (needed as usize).saturating_add(4)];
            continue;
        }
        result.context(what)?;
        list.truncate(count as usize);
        let names = list.iter().map(|one| from_units(&one.strAppName));
        return Ok(names
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .collect());
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn whoever_has_a_file_open_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        let file = File::create(&path).unwrap();
        let names = of(&path);
        assert_eq!(names.len(), 1, "{names:?}");
        drop(file);
        assert!(of(&path).is_empty());
        assert!(of(&folder.path().join("missing")).is_empty());
    }
}
