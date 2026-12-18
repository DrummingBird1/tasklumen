//! The list of processes.
//!
//! Sizes are in bytes, rates are per second.

use super::{EngineKind, GroupId, Mono, ProcId, Ratio, Sig, Ticks, Why, fresh_enough_to_name};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ops::Deref, sync::Arc, time::Duration};

/// All processes that were running, except "idle", and a way to find one.
///
/// The fields are those of [`ProcList`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "ProcList", into = "ProcList")]
pub struct ProcSnapshot {
    list: ProcList,
    index: HashMap<ProcId, u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcList {
    pub rows: Vec<ProcRow>,
    /// Processes that were in the list before and are not any more.
    pub ended: Vec<ProcId>,
    /// How often the list is read at the moment.
    pub period_ms: u32,
    /// Processes that started and ended between two readings.
    pub missed: Sig<u32>,
    /// The readings of `disk`, `net` and `gpu` in the rows. They can have other sources than the
    /// list. `None` while nobody reads them.
    pub disk: Option<Cadence>,
    pub net: Option<Cadence>,
    pub gpu: Option<Cadence>,
}

/// When something was read, and how often it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cadence {
    pub at: Mono,
    pub period_ms: u32,
}

impl Cadence {
    /// Whether the reading is recent enough to name an app as the cause.
    pub fn can_name(self, now: Mono) -> bool {
        fresh_enough_to_name(
            now.since(self.at),
            Duration::from_millis(self.period_ms.into()),
        )
    }
}

impl From<ProcList> for ProcSnapshot {
    fn from(list: ProcList) -> Self {
        let index = (0..)
            .zip(&list.rows)
            .map(|(place, row)| (row.id, place))
            .collect();
        Self { list, index }
    }
}

impl From<ProcSnapshot> for ProcList {
    fn from(procs: ProcSnapshot) -> Self {
        procs.list
    }
}

impl Deref for ProcSnapshot {
    type Target = ProcList;

    fn deref(&self) -> &ProcList {
        &self.list
    }
}

impl ProcSnapshot {
    pub fn get(&self, id: ProcId) -> Option<&ProcRow> {
        self.rows.get(*self.index.get(&id)? as usize)
    }
}

/// One process.
///
/// A field that is not a [`Sig`] always comes with the list of processes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcRow {
    pub id: ProcId,
    /// `None` if the parent has ended, or if its number now belongs to another process.
    pub parent: Option<ProcId>,
    pub name: Arc<str>,
    pub class: ProcClass,
    pub session: u32,
    pub group: GroupId,
    pub cpu: Sig<Ratio>,
    /// As Windows 11 shows it, as a share. It can be above 1. Only while a page shows it.
    pub cpu_utility: Sig<f32>,
    pub cpu_time: Ticks,
    pub cycles: u64,
    /// The busiest thread, as a share of ONE logical processor.
    pub max_thread_cpu: Sig<Ratio>,
    /// The working set: all its memory that is in RAM, also what it shares with others.
    pub ws: u64,
    /// The memory that only this process uses. This is "memory" on the pages.
    pub ws_private: u64,
    pub ws_peak: u64,
    /// The change since the reading before.
    pub ws_delta: Sig<i64>,
    pub commit: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub faults: u32,
    pub faults_delta: Sig<u32>,
    /// Page faults that had to read from a disk.
    pub hard_faults: Sig<f32>,
    /// The base priority; 8 is normal.
    pub priority: i8,
    pub threads: u32,
    pub handles: u32,
    /// Everything that was read and written since the start: files, pipes, network, devices.
    pub io: IoTotals,
    pub io_rate: Sig<IoRate>,
    /// What really went to or came from a disk.
    pub disk: Sig<RwRate>,
    pub net: Sig<NetRate>,
    pub gpu: Sig<GpuUse>,
    pub gpu_mem: Sig<GpuMem>,
    pub state: ProcState,
    pub eco: Sig<Eco>,
    /// Windows stops when this process ends. `AccessDenied` means that nobody knows, and never
    /// "no".
    pub critical: Sig<bool>,
    /// The number of the job object that it belongs to; 0 if to none.
    pub job: Sig<u32>,
    /// Columns that are read only for the rows on the screen.
    pub slow: Option<Arc<ProcSlow>>,
}

/// Processes without a program file are parts of Windows itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProcClass {
    Program,
    System,
    SecureSystem,
    Registry,
    MemoryCompression,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProcState {
    Running,
    /// All its threads are stopped.
    Suspended,
    /// One of its windows does not react.
    NotResponding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Eco {
    Off,
    /// Windows saves power on it.
    Throttled,
    /// Throttled, and with the lowest priority.
    EfficiencyMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoTotals {
    pub read_ops: u64,
    pub write_ops: u64,
    pub other_ops: u64,
    pub read: u64,
    pub write: u64,
    pub other: u64,
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IoRate {
    pub read: f32,
    pub write: f32,
    pub other: f32,
}

impl IoRate {
    /// The signal `proc.io`.
    pub fn read_write(self) -> f32 {
        self.read + self.write
    }
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RwRate {
    pub read: f32,
    pub write: f32,
}

impl RwRate {
    pub fn total(self) -> f32 {
        self.read + self.write
    }
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetRate {
    pub rx: f32,
    pub tx: f32,
}

impl NetRate {
    pub fn total(self) -> f32 {
        self.rx + self.tx
    }
}

/// The busiest engine of all graphics cards together.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GpuUse {
    pub load: Ratio,
    pub engine: EngineKind,
}

/// Windows is known to count this wrong for some apps. It is shown, but no app is blamed for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuMem {
    pub dedicated: u64,
    pub shared: u64,
}

/// What can be read only with a handle to the process or from its program file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcSlow {
    pub at: Mono,
    pub path: Sig<Arc<str>>,
    pub command_line: Sig<Arc<str>>,
    pub description: Sig<Arc<str>>,
    pub publisher: Sig<Arc<str>>,
    pub user: Sig<Arc<str>>,
    pub elevated: Sig<bool>,
    pub uac_virtualization: Sig<UacVirtualization>,
    pub arch: Sig<Arch>,
    pub gdi_objects: Sig<u32>,
    pub user_objects: Sig<u32>,
    pub dep: Sig<bool>,
    pub cfg: Sig<bool>,
    pub shadow_stack: Sig<bool>,
    pub dpi: Sig<DpiAwareness>,
    pub os_context: Sig<OsContext>,
    /// Windows saves power on it. Together with the priority this gives [`ProcRow::eco`].
    pub throttled: Sig<bool>,
}

impl ProcSlow {
    /// For a process that nothing is known about, for example because Windows refuses to open it.
    pub fn missing(at: Mono, why: Why) -> Self {
        Self {
            at,
            path: Sig::Unavailable(why),
            command_line: Sig::Unavailable(why),
            description: Sig::Unavailable(why),
            publisher: Sig::Unavailable(why),
            user: Sig::Unavailable(why),
            elevated: Sig::Unavailable(why),
            uac_virtualization: Sig::Unavailable(why),
            arch: Sig::Unavailable(why),
            gdi_objects: Sig::Unavailable(why),
            user_objects: Sig::Unavailable(why),
            dep: Sig::Unavailable(why),
            cfg: Sig::Unavailable(why),
            shadow_stack: Sig::Unavailable(why),
            dpi: Sig::Unavailable(why),
            os_context: Sig::Unavailable(why),
            throttled: Sig::Unavailable(why),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UacVirtualization {
    NotAllowed,
    Off,
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arch {
    X86,
    X64,
    Arm32,
    Arm64,
    /// ARM64 code that can load x64 libraries.
    Arm64Ec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DpiAwareness {
    Unaware,
    System,
    PerMonitor,
    PerMonitorV2,
    UnawareScaled,
}

/// The newest version of Windows that a program says it knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OsContext {
    Vista,
    Seven,
    Eight,
    EightOne,
    Ten,
}
