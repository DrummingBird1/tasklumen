//! Reads from Windows what happens on this PC.
//!
//! Five threads share the work, so that a call that never comes back stops only a part of it:
//!
//! - `probe-sampler` reads processor, memory and the list of processes, and makes the snapshots.
//! - `probe-device` asks drivers: disks, network adapters, graphics cards, performance counters.
//! - `probe-notify` has a hidden window and gets the reports of Windows.
//! - `probe-watch` looks at the windows of other programs and reads the event log.
//! - `probe-worker` opens files and other processes, asks services, and answers questions.
//!
//! Collectors only copy what Windows says. The numbers that people see are calculated in
//! `tasklumen_core::derive`.

#![cfg(windows)]
#![deny(
    unsafe_code,
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]
#![cfg_attr(test, allow(clippy::arithmetic_side_effects))]

#[allow(unsafe_code)]
mod late;
#[allow(unsafe_code)]
mod nt;
#[allow(unsafe_code)]
mod win;

mod collect;
mod core_windows;
mod crew;
mod device;
mod facts;
pub mod guard;
mod jobs;
mod live;
mod notify;
mod options;
mod query;
mod rounds;
mod sampler;
mod scan;
mod sched;
mod shared;
mod watch;
mod worker;

pub use live::LiveProbe;
pub use options::{DiskTest, ProbeOptions, Screen, StartInfo, Streams};
pub use scan::scan_child;
