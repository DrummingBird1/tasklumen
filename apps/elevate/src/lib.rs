//! Approves one connection to the service.
//!
//! The app starts this program, and Windows asks for an administrator. It asks the service who
//! wants the approval, looks at that program, and approves it or not. It shows no window, so there
//! is one question and not two.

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

mod approve;
mod win;

use std::process::ExitCode;

/// The whole program.
pub fn run() -> ExitCode {
    win::run()
}
