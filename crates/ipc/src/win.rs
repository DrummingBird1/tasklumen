//! Everything that calls Windows.

pub mod client;
pub mod clock;
pub mod error;
pub mod event;
pub mod event_log;
pub mod file;
pub mod folders;
pub mod handle;
pub mod harden;
pub mod impersonation;
pub mod install;
pub mod instance;
pub mod process;
pub mod random;
pub mod registry;
pub mod replacement;
pub mod sd;
pub mod server;
pub mod shell;
pub mod sid;
pub mod tasks;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod token;
pub mod wait;
pub mod wide;
