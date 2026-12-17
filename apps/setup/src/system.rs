//! What setup needs from the PC.
//!
//! The steps know nothing else. So a test can run them on a PC that exists only in memory, and stop
//! them anywhere. [`crate::win::pc`] is the real one.

use crate::problem::Problem;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::registry::Registry;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_USER_MAPPED_FILE,
};

/// What is at a path. A link is not followed: it is [`Kind::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Nothing,
    File,
    Folder,
    Other,
}

/// Files and folders inside the install folder. Nothing here follows a link.
pub trait Disk {
    fn kind(&self, path: &Path) -> Result<Kind>;

    /// Nobody but an administrator can change what is in it. If it exists already, it must not
    /// belong to a user.
    fn create_folder(&self, path: &Path) -> std::result::Result<(), Problem>;

    /// Creates a file, saves it and reads it back. An error if something is there.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<()>;

    /// An error if there is no file, or one with more than `most` bytes.
    fn read(&self, path: &Path, most: u64) -> Result<Vec<u8>>;

    /// `None`: there is no file.
    fn sha256(&self, path: &Path) -> Result<Option<[u8; 32]>>;

    /// Moves a file to a path where another one may be, in one step. Windows refuses that while
    /// the other one is in use: see [`is_held`].
    fn replace(&self, from: &Path, to: &Path) -> Result<()>;

    /// Gives a file a new name that nothing has. Windows allows that for a running program too.
    fn rename(&self, from: &Path, to: &Path) -> Result<()>;

    /// Deletes a file. No error if there is none. Windows refuses that while it is in use.
    fn remove(&self, path: &Path) -> Result<()>;

    /// Deletes an empty folder. Returns whether it is gone, also if it did not exist.
    fn remove_folder(&self, path: &Path) -> Result<bool>;

    /// When Windows starts the next time it moves this file, or deletes it. A folder is only
    /// deleted if it is empty by then.
    fn at_restart(&self, from: &Path, to: Option<&Path>) -> Result<()>;

    /// Whether a program runs from this file.
    fn is_in_use(&self, path: &Path) -> Result<bool>;

    /// The names of the folders directly in this one.
    fn folders(&self, path: &Path) -> Result<Vec<String>>;
}

/// Windows did not touch a file because a program runs from it or has it open.
pub fn is_held(error: &WinError) -> bool {
    [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_USER_MAPPED_FILE,
    ]
    .into_iter()
    .any(|one| error.is(one))
}

/// The Tasklumen of this Windows session. There is only one, from whatever folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum App {
    Nobody,
    /// It belongs to our installation.
    Installed(AppVersion),
    PerUser,
    Portable,
    /// It belongs to another account.
    Unreachable,
}

/// What only the user can decide. In silent mode the answer is always no.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question<'a> {
    /// These programs have this file open. Yes: try again.
    HeldOpen(&'a Path, &'a [String]),
    /// A copy is running that does not belong to this installation. Yes: look again, because the
    /// user has closed it.
    OtherCopy,
    /// The running app does not close. Yes: wait again.
    AppStays,
    /// Yes: install a version over this one, although it is older.
    Older {
        installed: &'a AppVersion,
        new: &'a AppVersion,
    },
}

/// What setup is doing, for its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Copying,
    Service,
    Launcher,
    Closing,
    Starting,
    Finishing,
    GoingBack,
    Removing,
}

pub trait System: Disk {
    /// `HKEY_LOCAL_MACHINE`
    type Machine: Registry;

    fn install(&self) -> &Install;
    fn machine(&self) -> &Self::Machine;
    /// Seconds since 1970.
    fn unix_now(&self) -> i64;
    fn pause(&self, time: Duration);
    /// The file of this program.
    fn own_image(&self) -> &Path;

    /// No window and no question.
    fn is_silent(&self) -> bool;
    fn doing(&self, what: Doing);
    fn ask(&self, question: Question) -> bool;

    /// Deletes the file of the lock, although we hold it.
    fn remove_lock(&self) -> Result<()>;

    /// Starts a program of a version once: it looks at itself and ends.
    fn self_check(&self, program: &Path) -> std::result::Result<(), Problem>;

    /// Lets the setup program of this version do [`crate::register::run`]. Only it knows what its
    /// version needs in Windows.
    fn register(&self, version: &AppVersion) -> std::result::Result<(), Problem>;

    /// The programs that have this file open, by name.
    fn holders(&self, path: &Path) -> Vec<String>;

    /// Creates the service or changes it, and reads every setting back. Returns when that is on the
    /// disk, with everything that was written to `SYSTEM` before.
    fn set_up_service(&self, program: &Path) -> Result<()>;
    /// `None`: there is no service.
    fn service_program(&self) -> Result<Option<PathBuf>>;
    /// Returns when it has ended. No error if there is none.
    fn stop_service(&self) -> Result<()>;
    /// Starts the service and says hello. It must be the one of this version.
    fn ask_service(&self, version: &AppVersion) -> std::result::Result<(), Problem>;
    /// Returns when it is gone, and when that is on the disk with everything that was written to
    /// `SYSTEM` before. No error if there is none.
    fn delete_service(&self) -> Result<()>;

    /// See [`crate::replace::register_tasks`].
    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()>;
    /// See [`crate::replace::remove_tasks`].
    fn remove_tasks(&self) -> Result<()>;
    /// See [`crate::replace::check_launcher`].
    fn check_launcher(&self) -> Result<()>;
    /// See [`crate::replace::off`].
    fn turn_replacement_off(&self) -> std::result::Result<(), Problem>;
    /// See [`crate::replace::undo_unfinished`].
    fn undo_unfinished_replacement(&self) -> std::result::Result<(), Problem>;

    /// Our entry in the Start menu of all users.
    fn write_shortcut(&self) -> Result<()>;
    fn remove_shortcut(&self) -> Result<()>;

    fn app(&self) -> Result<App>;
    /// What the running app says about itself. `None`: it does not answer.
    fn app_status(&self) -> Option<AppStatus>;
    /// Asks the running app to save and to end. Returns whether it has.
    fn close_app(&self) -> Result<bool>;
    /// Starts the app of a version as the signed-in user, with its window.
    fn start_app(&self, version: &AppVersion) -> std::result::Result<(), Problem>;
    /// The same, and waits until it has shown that it works.
    /// See [`tasklumen_update::win::proof::prove`].
    fn prove_app(
        &self,
        version: &AppVersion,
        old: Option<&AppStatus>,
    ) -> std::result::Result<(), Problem>;
    /// Ends every app and every `tl` of a version. Only for one that does not work.
    fn end_programs(&self, version: &AppVersion) -> Result<()>;
    /// Lets the app of this version remove its own traces from the profile of the signed-in user.
    /// It asks him about settings and history. Returns whether that was possible.
    fn remove_user_data(&self, version: &AppVersion) -> bool;
}
