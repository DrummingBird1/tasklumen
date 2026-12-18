//! How the programs of Tasklumen talk to each other, and what those with high rights share.
//!
//! The modules of this level are pure: no Windows, no clock, no files. They read what other
//! programs send, so nothing in them may panic or reserve memory because somebody claims a length.
//! Everything that calls Windows is in [`win`].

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
pub mod bounded;
#[forbid(unsafe_code)]
pub mod frame;
#[forbid(unsafe_code)]
pub mod hex;
#[forbid(unsafe_code)]
pub mod ids;
#[forbid(unsafe_code)]
pub mod instance;
#[forbid(unsafe_code)]
pub mod last_result;
#[forbid(unsafe_code)]
pub mod msg;
#[forbid(unsafe_code)]
pub mod names;
#[forbid(unsafe_code)]
pub mod page;
#[forbid(unsafe_code)]
pub mod verdict;
#[forbid(unsafe_code)]
pub mod version;

#[cfg(windows)]
pub mod win;
