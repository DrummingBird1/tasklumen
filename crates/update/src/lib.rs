//! New versions of Tasklumen: what a release is, whether it is ours, whether it may be installed,
//! and what is in its package.
//!
//! The app asks these questions to offer an update. Setup asks them again with administrator
//! rights and believes nothing that the app has found out.
//!
//! Everything here reads files that somebody else may have written. So nothing may panic or
//! reserve memory because a file claims a length.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

#[forbid(unsafe_code)]
mod keys;
#[forbid(unsafe_code)]
pub mod order;
#[forbid(unsafe_code)]
pub mod package;
#[forbid(unsafe_code)]
pub mod release;
#[cfg(any(test, feature = "test-support"))]
#[forbid(unsafe_code)]
pub mod testing;
#[forbid(unsafe_code)]
pub mod verify;
#[cfg(windows)]
pub mod win;

use order::Order;
use std::fmt;

/// Why a release or its package is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// This program was built before there were keys. It can check nothing, so it accepts nothing.
    NoKeys,
    /// A manifest or a package is larger than any of ours.
    TooLarge,
    BadSignature,
    /// None of the signatures is from a key that this program knows.
    UnknownKey,
    RevokedKey,
    /// Not written the way our files are.
    Malformed,
    WrongProduct,
    /// A beta version, and the user has not asked for those.
    WrongChannel,
    /// For other PCs, or for the other kind of copy.
    WrongTarget,
    /// The server gave something older than we have already seen.
    Stale {
        seen: Order,
        got: Order,
    },
    OldEpoch,
    /// The number is higher than it can be by now.
    Jump,
    /// Only a release signed with the recovery key may begin a new epoch.
    EpochNeedsRecovery,
    Expired,
    HashMismatch,
    SizeMismatch,
}

/// For the log and for `tl doctor`. The app has its own words in the language of the user.
impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::NoKeys => "this version has no keys to check a release with",
            Self::TooLarge => "the file is too large",
            Self::BadSignature => "the signature is wrong",
            Self::UnknownKey => "the release is not signed with a key that this version knows",
            Self::RevokedKey => "the key of the signature is no longer valid",
            Self::Malformed => "the file is damaged",
            Self::WrongProduct => "the release belongs to another program",
            Self::WrongChannel => "the release is a beta version",
            Self::WrongTarget => "the release has no files for this PC",
            Self::Stale { seen, got } => {
                return write!(
                    f,
                    "the release {}.{} is older than {}.{}, which was seen before",
                    got.epoch, got.seq, seen.epoch, seen.seq
                );
            }
            Self::OldEpoch => "the release is from before a change of the keys",
            Self::Jump => "the number of the release is too high",
            Self::EpochNeedsRecovery => "the release is not signed with the recovery key",
            Self::Expired => "the release is too old to be trusted",
            Self::HashMismatch => "the files are not those of the release",
            Self::SizeMismatch => "the files do not have the size that the release says",
        };
        f.write_str(text)
    }
}

impl std::error::Error for UpdateError {}
