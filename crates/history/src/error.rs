//! Why there is no history in a file.

use std::{error::Error, fmt};

/// The file is left as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// Nothing was written yet, or the user deleted it.
    NoFile,
    /// An older version wrote it, and it must not be changed yet.
    Older,
    /// A newer version wrote it.
    Newer,
    /// The folder is on another PC. There, nobody could read while the app writes.
    OnNetwork,
    /// It is no history, or a part of it cannot be read.
    Damaged,
    /// Anything else, in the words of SQLite or Windows.
    Failed(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoFile => "there is no history yet",
            Self::Older => "the history is from an older version and was not converted yet",
            Self::Newer => "the history is from a newer version",
            Self::OnNetwork => "the history cannot be kept on a network drive",
            Self::Damaged => "the history is damaged",
            Self::Failed(why) => return write!(f, "the history cannot be used: {why}"),
        })
    }
}

impl Error for StoreError {}
