//! Turning the replacement of Windows Task Manager on and off.
//!
//! If the value in the registry names a program that cannot run, the PC has no task manager. So
//! nothing here leaves such a value behind, and a task of Windows removes it when that happens
//! later.

mod previous;
mod steps;
mod tasks;
mod win;

use self::steps::Pc;
use self::win::ThisPc;
use crate::lock::Lock;
use std::fmt;
use std::path::PathBuf;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::registry::Value;
use tasklumen_ipc::win::replacement::Obstacle;

/// Turns it on. Changes nothing unless everything has been checked, and goes back after an error.
///
/// `instead_of` is the [fingerprint](tasklumen_ipc::win::replacement::fingerprint) of the value of
/// another tool, if the user has agreed to replace that tool.
pub fn on(lock: &Lock, instead_of: Option<[u8; 32]>) -> Result<(), OnError> {
    steps::on(&ThisPc::new(lock.install()), instead_of)
}

/// Why it was not turned on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnError {
    /// It cannot work here, or must not. Nothing was changed.
    Refused(Reason),
    /// A step failed. Everything is as it was before.
    Undone(WinError),
    /// A step failed, and then the way back too. The user needs the
    /// [repair line](tasklumen_ipc::win::replacement::repair_line).
    NotUndone(WinError, OffError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Only the installed copy can do this, and the launcher must be there.
    NotInstalled,
    /// An earlier setup has not finished.
    UnfinishedSetup,
    Obstacle(Obstacle),
    /// The launcher cannot run with administrator rights.
    BlockedElevated(WinError),
    /// The launcher cannot run as the signed-in user.
    BlockedForUser(WinError),
}

/// Turns it off and removes the tasks. Also the way back after an error, and the repair. Every
/// step can be done again.
///
/// A task that cannot be removed does no harm any more, so it is no error here. Whoever wants to
/// tell the user calls [`remove_tasks`] afterwards.
pub fn off(lock: &Lock) -> Result<Now, OffError> {
    steps::off(&ThisPc::new(lock.install()))
}

/// What opens now when somebody asks for Windows Task Manager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Now {
    TaskManager,
    /// The tool that did it before us.
    Previous(Value),
    /// Windows Task Manager, because the program of the previous tool does not exist any more. This
    /// is its old value, for the report.
    PreviousIsGone(Value),
    /// Another tool has taken our place meanwhile. It stays.
    OtherTool(Value),
}

/// Why it is not off. The tasks and all files stay, and the same can be tried again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OffError {
    Windows(WinError),
    /// Windows starts this program, which nobody has expected.
    WrongProgram(PathBuf),
}

/// Finishes the way back if turning it on or off was interrupted. `None`: there is nothing to do.
pub fn undo_unfinished(lock: &Lock) -> Result<Option<Now>, OffError> {
    steps::undo_unfinished(&ThisPc::new(lock.install()))
}

/// Registers the two tasks again as this version needs them, and removes all others in our folder.
/// Does nothing while the replacement is off.
///
/// The guard accepts every launcher with one of these hashes. During an exchange of the launcher
/// there are two.
pub fn register_tasks(lock: &Lock, launchers: &[[u8; 32]]) -> Result<(), WinError> {
    steps::register_tasks(&ThisPc::new(lock.install()), launchers)
}

/// After an exchange of the launcher: it can run with administrator rights and as the signed-in
/// user, and if the replacement is on, Windows really starts it. If the guard was faster and has
/// removed our value, that is no error. The app then offers to turn it on again.
pub fn check_launcher(lock: &Lock) -> Result<(), WinError> {
    steps::check_launcher(&ThisPc::new(lock.install()))
}

/// Removes our folder in the Task Scheduler with everything in it. No error if there is none.
pub fn remove_tasks(lock: &Lock) -> Result<(), WinError> {
    ThisPc::new(lock.install()).remove_tasks()
}

impl From<WinError> for OffError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl fmt::Display for OffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows(error) => error.fmt(f),
            Self::WrongProgram(path) => write!(f, "Windows starts {}", path.display()),
        }
    }
}

impl std::error::Error for OffError {}
