//! Setup: installs, updates and removes Tasklumen, and the replacement of Windows Task Manager.
//!
//! It changes what belongs to the whole PC, with administrator rights. So every change has a way
//! back, and that way works after a power cut too. Nothing that a normal user can write is trusted:
//! not the folder of the download, not the environment, not a path on the command line.

#![cfg(windows)]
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

pub mod apply;
pub mod args;
pub mod entry;
pub mod files;
pub mod install;
pub mod journal;
pub mod list;
pub mod lock;
pub mod message;
pub mod per_user;
pub mod problem;
pub mod register;
pub mod repair;
pub mod replace;
mod run;
pub mod steps;
pub mod system;
pub mod texts;
pub mod ui;
pub mod uninstall;
pub mod upgrade;
pub mod win;

#[cfg(test)]
pub mod fake;
#[cfg(test)]
mod interruptions;
#[cfg(test)]
mod scenarios;

pub use run::run;

/// All files of this version, for [`tasklumen_update::package::Payload::parse`]. Only the program
/// that people download has them. The installed one works with a package.
pub const PAYLOAD: Option<&[u8]> = include!(concat!(env!("OUT_DIR"), "/payload.rs"));
