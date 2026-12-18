//! Why setup could not do something.
//!
//! The text of a [`Problem`] is one line in English, for the result that the app shows and for a
//! report. What the user reads stands in [`crate::texts`].

use crate::lock::LockError;
use crate::replace::{OffError, OnError};
use std::fmt;
use std::path::{Path, PathBuf};
use tasklumen_ipc::names::exit;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::WinError;
use tasklumen_update::UpdateError;
use tasklumen_update::win::OpenError;
use tasklumen_update::win::proof::NotProven;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Windows(WinError),
    /// Another setup is running.
    Busy,
    /// This needs administrator rights, and nobody can be asked for them.
    NoAdministrator,
    /// The journal is not from this setup and not from an older one. The setup of this version may
    /// understand it.
    UnknownJournal(Option<AppVersion>),
    /// An earlier setup has not finished, and this command does not do that for it.
    UnfinishedSetup,
    /// Setup did not put there what is at this path, or somebody has changed it. So setup does not
    /// touch it.
    NotOurs(PathBuf),
    /// The files do not belong in a folder of a version, or there are too many.
    BadPayload,
    /// This program does not run on this PC, or finds something wrong with itself. Without a
    /// number it did not end in time.
    SelfCheck(PathBuf, Option<u32>),
    /// The setup program of this version did not do its part.
    Register(AppVersion, String),
    /// Nothing has asked this setup program to do a part.
    NotAsked,
    /// What was done has not had the effect that it must have.
    NoEffect(u8),
    /// The service does not say hello.
    Service(String),
    /// Programs have this file open, and Windows does not even let us rename it.
    HeldOpen(PathBuf, Vec<String>),
    /// The running app did not close in time.
    AppStays,
    /// A per-user or portable copy is running, and nobody has allowed us to close it.
    OtherCopy,
    /// Nobody is signed in here, so the new version cannot show that it works.
    NoUser(WinError),
    NotProven(NotProven),
    ReplacementStays(OffError),
    ReplacementRefused(OnError),
    Package(UpdateError),
    /// The path of the package does not lead to a file on a disk of this PC.
    NotLocal,
    /// Only the setup program of the installed version may do this.
    NotInstalled,
    /// The installed version is newer, and nobody has said that he wants the older one.
    Older(AppVersion),
    /// Nobody may install this version any more, because somebody else had our key at that time.
    OldEpoch,
    /// The registry does not say which releases were installed here, so this one may be older.
    UnknownOrder,
    /// A per-user copy belongs to a normal user, and this program has administrator rights.
    ElevatedPerUser,
    /// The files are damaged and this program has no others.
    Damaged(PathBuf),
    /// The program that shows the question has no files in it.
    NoPayload,
}

impl Problem {
    /// What the program returns for it.
    pub fn exit_code(&self) -> u32 {
        match self {
            Self::OtherCopy | Self::Busy => exit::IN_USE,
            Self::NoAdministrator => exit::NEEDS_ADMINISTRATOR,
            _ => exit::FAILED_AND_UNDONE,
        }
    }
}

impl From<WinError> for Problem {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl From<OffError> for Problem {
    fn from(error: OffError) -> Self {
        Self::ReplacementStays(error)
    }
}

impl From<UpdateError> for Problem {
    fn from(error: UpdateError) -> Self {
        Self::Package(error)
    }
}

impl From<OpenError> for Problem {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::NotLocal => Self::NotLocal,
            OpenError::Windows(error) => Self::Windows(error),
            OpenError::Package(error) => Self::Package(error),
        }
    }
}

impl From<LockError> for Problem {
    fn from(error: LockError) -> Self {
        match error {
            LockError::Taken => Self::Busy,
            LockError::Free => Self::NotAsked,
            LockError::Windows(error) => Self::Windows(error),
        }
    }
}

/// The name is enough for a report, and a path could say who uses this PC.
fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows(error) | Self::ReplacementStays(OffError::Windows(error)) => error.fmt(f),
            Self::Busy => f.write_str("another setup is running"),
            Self::NoAdministrator => f.write_str("this needs administrator rights"),
            Self::UnknownJournal(Some(version)) => {
                write!(f, "setup {version} has not finished its work")
            }
            Self::UnknownJournal(None) => f.write_str("another setup has not finished its work"),
            Self::UnfinishedSetup => f.write_str("an earlier setup has not finished its work"),
            Self::NotOurs(path) => write!(f, "{} is not from this setup", name(path)),
            Self::BadPayload => f.write_str("the files of the new version are not complete"),
            Self::SelfCheck(program, Some(code)) => {
                write!(f, "the check of {} returned {code}", name(program))
            }
            Self::SelfCheck(program, None) => {
                write!(f, "the check of {} did not end", name(program))
            }
            Self::Register(version, text) => write!(f, "setup {version}: {text}"),
            Self::NotAsked => f.write_str("there is nothing to register now"),
            Self::NoEffect(step) => write!(f, "step {step} had no effect"),
            Self::Service(text) => write!(f, "the service does not answer: {text}"),
            Self::HeldOpen(file, programs) if programs.is_empty() => {
                write!(f, "a program has {} open", name(file))
            }
            Self::HeldOpen(file, programs) => {
                write!(f, "{} has {} open", programs.join(", "), name(file))
            }
            Self::AppStays => f.write_str("the running Tasklumen did not close"),
            Self::OtherCopy => f.write_str("another copy of Tasklumen is running"),
            Self::NoUser(error) => write!(f, "nothing can be started as the user: {error}"),
            Self::NotProven(reason) => reason.fmt(f),
            Self::ReplacementStays(error) => error.fmt(f),
            Self::ReplacementRefused(OnError::Refused(reason)) => {
                write!(f, "the replacement is not possible: {reason:?}")
            }
            Self::ReplacementRefused(OnError::Undone(error)) => error.fmt(f),
            Self::ReplacementRefused(OnError::NotUndone(error, off)) => {
                write!(f, "{error}, and then: {off}")
            }
            Self::Package(error) => error.fmt(f),
            Self::NotLocal => f.write_str("the package is not on a disk of this PC"),
            Self::NotInstalled => f.write_str("this is not the installed setup"),
            Self::Older(installed) => write!(f, "the newer version {installed} is installed"),
            Self::OldEpoch => f.write_str("this version must not be installed any more"),
            Self::UnknownOrder => f.write_str("nobody knows which versions were installed here"),
            Self::ElevatedPerUser => {
                f.write_str("a per-user copy is not installed with administrator rights")
            }
            Self::Damaged(path) => write!(f, "{} is damaged", name(path)),
            Self::NoPayload => f.write_str("this setup program contains no files"),
        }
    }
}

impl std::error::Error for Problem {}
