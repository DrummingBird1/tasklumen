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
#[cfg_attr(not(feature = "engine"), allow(dead_code, unused_imports))]
mod late;
#[allow(unsafe_code)]
#[cfg_attr(not(feature = "engine"), allow(dead_code, unused_imports))]
mod nt;
#[allow(unsafe_code)]
#[cfg_attr(not(feature = "engine"), allow(dead_code, unused_imports))]
mod win;

#[cfg(feature = "engine")]
#[allow(unsafe_code)]
mod act;
#[cfg(feature = "engine")]
mod collect;
#[cfg_attr(not(feature = "engine"), allow(dead_code))]
mod core_windows;
#[cfg(feature = "engine")]
mod crew;
#[cfg(feature = "engine")]
mod device;
#[cfg(feature = "engine")]
mod facts;
pub mod guard;
#[cfg(feature = "engine")]
mod jobs;
#[cfg(feature = "engine")]
mod live;
#[cfg(feature = "engine")]
mod notify;
#[cfg(feature = "engine")]
mod options;
#[cfg(feature = "engine")]
mod query;
#[cfg(feature = "engine")]
mod rounds;
#[cfg(feature = "engine")]
mod sampler;
#[cfg(feature = "engine")]
mod scan;
#[cfg(feature = "engine")]
mod sched;
#[cfg_attr(not(feature = "engine"), allow(dead_code))]
mod security_list;
#[cfg(feature = "service")]
pub mod service;
#[cfg(feature = "engine")]
mod shared;
#[cfg(feature = "engine")]
mod watch;
#[cfg(feature = "engine")]
mod worker;

#[cfg(feature = "engine")]
pub use act::LocalActions;
#[cfg(feature = "engine")]
pub use live::LiveProbe;
#[cfg(feature = "engine")]
pub use options::{DiskTest, ProbeOptions, Screen, StartInfo, Streams};
#[cfg(feature = "engine")]
pub use scan::scan_child;
