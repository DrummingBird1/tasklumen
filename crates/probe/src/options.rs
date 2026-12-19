//! What the app tells the probe, and what it asks besides the snapshots.

use std::path::PathBuf;
use tasklumen_core::{history::HistorySink, model::Speed, rules::Thresholds};

/// What [`crate::LiveProbe::start`] needs.
pub struct ProbeOptions {
    pub thresholds: Thresholds,
    /// Gets every snapshot, with what the rules say about it.
    pub history: Box<dyn HistorySink + Send>,
    pub speed: Speed,
    /// The user signs out, the PC shuts down, or setup replaces the program. The function has to
    /// save everything and end the process within 3 seconds.
    pub on_session_end: Box<dyn Fn() + Send>,
    /// The PC goes to sleep. Windows waits about 2 seconds for the function, so it saves what
    /// matters and nothing more.
    pub on_sleep: Box<dyn Fn() + Send>,
}

/// What [`crate::LiveProbe::settled`] needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartInfo {
    /// Where files for a test may be written. `None`: write nothing.
    pub data_folder: Option<PathBuf>,
    /// The last test of the disk counters. A new result is in `Snapshot::caps`.
    pub disk_test: Option<DiskTest>,
}

/// The disk counters of a process can change their place with a new version of Windows. A test says
/// whether they are right. It is made once for each version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskTest {
    pub os_build: u32,
    pub right: bool,
}

/// What the optional service has to measure now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Streams {
    pub net: bool,
    pub disk: bool,
}

/// Whether a window can be seen at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    /// The session is locked.
    pub locked: bool,
    /// The display is off.
    pub dark: bool,
}
