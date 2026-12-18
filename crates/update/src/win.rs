//! Files and network.

pub mod copy;
mod disk;
pub mod exchange;
mod fetch;
mod http;
mod local;
pub mod proof;
pub mod store;

pub use fetch::{FetchError, Known, check, download};

use crate::UpdateError;
use crate::package::{MAX_PACKAGE, Package};
use std::fmt;
use std::io::Read;
use std::path::Path;
use tasklumen_ipc::win::error::{Context, WinError};
use windows::Win32::Foundation::ERROR_NOT_ENOUGH_MEMORY;

/// Reads a package from a path that a program without administrator rights has given to one that
/// has them.
///
/// The path is checked before anything opens it. Only a plain file on a disk of this PC is read:
/// for a path that leads to another PC, also through a link, Windows would send the password of
/// the administrator there in an encrypted form. While the file is read, nobody can exchange it or
/// a folder above it. Afterwards only the memory counts.
pub fn open(path: &Path) -> Result<Package, OpenError> {
    let what = "read a package";
    let file = local::open(path)?;
    let length = file.metadata().context(what)?.len();
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    if length > MAX_PACKAGE {
        return Err(UpdateError::TooLarge.into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| WinError::new(what, ERROR_NOT_ENOUGH_MEMORY))?;
    file.take(MAX_PACKAGE as u64)
        .read_to_end(&mut bytes)
        .context(what)?;
    Ok(Package::parse(bytes)?)
}

/// Why a package was not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The path leads to another PC, to a device or to a drive that is not built in.
    NotLocal,
    Windows(WinError),
    Package(UpdateError),
}

impl From<WinError> for OpenError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl From<UpdateError> for OpenError {
    fn from(error: UpdateError) -> Self {
        Self::Package(error)
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLocal => f.write_str("the package is not on a disk of this PC"),
            Self::Windows(error) => error.fmt(f),
            Self::Package(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

#[cfg(test)]
mod tests;
