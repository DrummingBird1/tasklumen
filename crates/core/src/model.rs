//! The data that everything else works with.
//!
//! A source of data fills a [`raw::RawTick`], [`crate::derive`] makes a [`Snapshot`] from it, and
//! the rules, the screen, the command line and the history read that.
//!
//! Two rules hold everywhere. A value that cannot be read is missing and has a reason; it is never
//! zero. And a process is always a [`ProcId`], because Windows uses the bare number again.

mod app;
mod basic;
mod column;
mod identity;
mod process;
mod query;
pub mod raw;
mod recording;
mod requests;
mod section;
mod signal;
mod snapshot;
mod source;
mod statics;
mod system;
mod tables;
mod timetable;
mod wake;
mod window;

pub use app::*;
pub use basic::*;
pub use column::*;
pub use identity::*;
pub use process::*;
pub use query::*;
pub use recording::*;
pub use requests::*;
pub use section::*;
pub use signal::*;
pub use snapshot::*;
pub use source::*;
pub use statics::*;
pub use system::*;
pub use tables::*;
pub use timetable::*;
pub use wake::*;
pub use window::*;
