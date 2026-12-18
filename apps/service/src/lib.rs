//! The optional Windows service. It reads what only an administrator may read, and does what an
//! administrator has approved.
//!
//! It runs as LocalSystem, so it is the most valuable target on the PC. It stays small: it writes
//! no files, starts no programs and uses no network, and every action runs with the rights of the
//! administrator who has approved it.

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

mod audit;
mod commit;
#[cfg(test)]
mod fake;
mod grant;
mod hub;
mod limits;
mod os;
mod outbox;
mod plan;
mod probe;
mod samples;
mod win;

use std::process::ExitCode;

/// The whole program.
pub fn run() -> ExitCode {
    win::run()
}
