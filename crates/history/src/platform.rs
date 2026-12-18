//! The files beside the database, and what only Windows knows about their drive.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub(crate) use drive::{free_bytes, is_on_network};

/// The path of a file that belongs to this one, such as `history.db-wal`.
pub(crate) fn beside(file: &Path, ending: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

/// The endings of the files of a database. The database itself comes first, because the others mean
/// nothing without it, but it can miss its newest rows without them.
const FILES: [&str; 3] = ["", "-wal", "-shm"];

pub(crate) fn delete_database(file: &Path) -> io::Result<()> {
    for ending in FILES {
        match fs::remove_file(beside(file, ending)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Renames all files of a database, or none of them.
pub(crate) fn rename_database(from: &Path, to: &Path) -> io::Result<()> {
    for (done, ending) in FILES.iter().enumerate() {
        match fs::rename(beside(from, ending), beside(to, ending)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                for ending in FILES[..done].iter().rev() {
                    let _ = fs::rename(beside(to, ending), beside(from, ending));
                }
                return Err(error);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Tries it again for a while, because another program can have a file open for a moment.
pub(crate) fn patiently(at_most: Duration, what: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match what() {
            Err(_) if start.elapsed() < at_most => thread::sleep(Duration::from_millis(50)),
            result => return result,
        }
    }
}

/// Held by the one process that writes the history. A second one, such as that of another session of
/// the same user, would overwrite what the first has just added to a row.
#[derive(Debug)]
pub(crate) struct Lock {
    _file: File,
}

impl Lock {
    pub(crate) fn take(history: &Path) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
            // Nobody else can open it, and Windows deletes it when this process ends, also after a
            // crash.
            options.share_mode(0);
            options.custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0);
        }
        let file = options.open(beside(history, "-lock")).map_err(|error| {
            // The text of Windows speaks of a file that nobody knows.
            const ERROR_SHARING_VIOLATION: i32 = 32;
            match error.raw_os_error() {
                Some(ERROR_SHARING_VIOLATION) => io::Error::other("another process writes it"),
                _ => error,
            }
        })?;
        #[cfg(not(windows))]
        file.try_lock()?;
        Ok(Self { _file: file })
    }
}

#[cfg(windows)]
mod drive {
    use std::path::Path;
    use windows::{
        Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumePathNameW},
        core::{HSTRING, PCWSTR},
    };

    /// `false` also if nobody can say it.
    pub(crate) fn is_on_network(path: &Path) -> bool {
        const DRIVE_REMOTE: u32 = 4;
        let path = HSTRING::from(path.as_os_str());
        let mut root = [0; 261];
        // SAFETY: `path` ends with a zero and lives longer than the call, and Windows gets the
        // length of `root`.
        if unsafe { GetVolumePathNameW(&path, &mut root) }.is_err() {
            return false;
        }
        // SAFETY: Windows has written a path into `root` that ends with a zero.
        (unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }) == DRIVE_REMOTE
    }

    /// What this user may still write in this folder.
    pub(crate) fn free_bytes(folder: &Path) -> Option<u64> {
        let folder = HSTRING::from(folder.as_os_str());
        let mut free = 0;
        // SAFETY: `folder` ends with a zero, and both live longer than the call.
        unsafe { GetDiskFreeSpaceExW(&folder, Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
}

#[cfg(not(windows))]
mod drive {
    use std::path::Path;

    pub(crate) fn is_on_network(_path: &Path) -> bool {
        false
    }

    pub(crate) fn free_bytes(_folder: &Path) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_holds_the_lock_and_it_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        let first = Lock::take(&file).unwrap();
        assert!(Lock::take(&file).is_err());
        drop(first);
        Lock::take(&file).unwrap();
        assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn all_files_of_a_database_move_or_none() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a.db"), folder.path().join("b.db"));
        for ending in FILES {
            fs::write(beside(&from, ending), ending).unwrap();
        }
        // SQLite opens its files in this way.
        let mut options = OpenOptions::new();
        options.read(true).share_mode(3);
        let reader = options.open(beside(&from, "-wal")).unwrap();
        assert!(rename_database(&from, &to).is_err());
        assert!(FILES.iter().all(|ending| beside(&from, ending).exists()));
        assert!(patiently(Duration::from_millis(60), || delete_database(&from)).is_err());
        drop(reader);
        // The database is gone already, and the others follow.
        rename_database(&from, &to).unwrap();
        assert!(!beside(&from, "-wal").exists());
        delete_database(&to).unwrap();
        assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_knows_the_drive_of_a_folder_that_does_not_exist_yet() {
        let folder = tempfile::tempdir().unwrap();
        assert!(free_bytes(folder.path()).is_some_and(|free| free > 0));
        assert!(!is_on_network(
            &folder.path().join("new").join("history.db")
        ));
        assert!(is_on_network(Path::new(r"\\localhost\C$\history.db")));
    }
}
