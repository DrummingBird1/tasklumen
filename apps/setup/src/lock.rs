//! One setup at a time.

use crate::win::disk::delete_open;
use std::cell::RefCell;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::error::{Context, WinError};
use tasklumen_ipc::win::file::create_new;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::sd::{LOCK_SDDL, LocalSd};
use windows::Win32::Foundation::{
    ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
};

/// Proof that no other setup changes anything. Whoever changes an installation needs it.
#[derive(Debug)]
pub struct Lock {
    install: Install,
    /// While this is open, nobody else can open the file. `None`: another setup has it open and
    /// waits for us.
    file: RefCell<Option<File>>,
}

impl Lock {
    /// The install folder must exist, and must have been checked.
    ///
    /// The file stays when the lock is gone and says nothing, so a power cut leaves no lock
    /// behind. Normal users cannot open it, or they could keep setup from working for ever.
    pub fn take(install: Install) -> Result<Self, LockError> {
        Self::open(install, Some(&LocalSd::new(LOCK_SDDL)?))
    }

    fn open(install: Install, access: Option<&LocalSd>) -> Result<Self, LockError> {
        let file = match open(&install) {
            Err(error) if error.is(ERROR_FILE_NOT_FOUND) => {
                // It closes again at once. Only the way in which everybody opens it decides who
                // gets it.
                create_new(&install.folder().join(file::LOCK), access).and_then(|created| {
                    drop(created);
                    open(&install)
                })
            }
            result => result,
        };
        match file {
            Ok(file) => Ok(Self {
                install,
                file: RefCell::new(Some(file)),
            }),
            // Another setup has created it in between.
            Err(error) if error.is(ERROR_SHARING_VIOLATION) || error.is(ERROR_FILE_EXISTS) => {
                Err(LockError::Taken)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// For the setup program of a version that another setup starts to do a part of its work. That
    /// one has the lock and waits.
    pub fn of_the_setup_that_waits(install: Install) -> Result<Self, LockError> {
        match open(&install) {
            Err(error) if error.is(ERROR_SHARING_VIOLATION) => Ok(Self {
                install,
                file: RefCell::new(None),
            }),
            Err(error) if !error.is(ERROR_FILE_NOT_FOUND) => Err(error.into()),
            _ => Err(LockError::Free),
        }
    }

    /// The installation that may be changed.
    pub fn install(&self) -> &Install {
        &self.install
    }

    /// Whether this setup has it. Not after [`Lock::remove`], and not in the part of the work of
    /// another setup.
    pub fn is_ours(&self) -> bool {
        self.file.borrow().is_some()
    }

    /// Deletes the file, because nothing else is left of the installation. From then on another
    /// setup may begin, so this is the last change to the folder.
    pub fn remove(&self) -> Result<(), WinError> {
        self.file.take().map_or(Ok(()), delete_open)
    }

    /// Like [`Lock::take`], in a folder of a test. There the user of the test may open the file.
    #[cfg(test)]
    pub(crate) fn for_test(folder: &std::path::Path) -> Self {
        Self::open(Install::at(folder.to_owned()), None).unwrap()
    }
}

/// With the right to delete it. Nobody reads or writes anything.
fn open(install: &Install) -> Result<File, WinError> {
    OpenOptions::new()
        .access_mode((FILE_READ_ATTRIBUTES | DELETE).0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(install.folder().join(file::LOCK))
        .context("open the lock of setup")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockError {
    /// Another setup is running.
    Taken,
    /// No setup is waiting for us, so somebody has started this by hand.
    Free,
    Windows(WinError),
}

impl From<WinError> for LockError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Taken => f.write_str("another setup is running"),
            Self::Free => f.write_str("only a running setup may start this"),
            Self::Windows(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LockError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_setup_gets_it() {
        let folder = tempfile::tempdir().unwrap();
        let install = || Install::at(folder.path().to_owned());
        let waits = || Lock::of_the_setup_that_waits(install()).err();
        assert_eq!(waits(), Some(LockError::Free));

        let lock = Lock::for_test(folder.path());
        assert_eq!(lock.install(), &install());
        assert_eq!(Lock::take(install()).err(), Some(LockError::Taken));
        // The setup of the new version works while the old one waits.
        assert_eq!(waits(), None);

        drop(lock);
        assert_eq!(waits(), Some(LockError::Free));
        // The file is still there and is no obstacle.
        assert!(folder.path().join(file::LOCK).is_file());
        let lock = Lock::take(install()).unwrap();
        assert!(lock.is_ours());
        lock.remove().unwrap();
        assert!(!lock.is_ours());
        assert!(!folder.path().join(file::LOCK).exists());
        assert_eq!(lock.remove(), Ok(()));
        assert_eq!(waits(), Some(LockError::Free));
    }

    #[test]
    fn without_a_folder_there_is_no_lock() {
        let folder = tempfile::tempdir().unwrap();
        let missing = Install::at(folder.path().join("missing"));
        let error = Lock::take(missing).unwrap_err();
        assert!(matches!(error, LockError::Windows(_)), "{error}");
    }
}
