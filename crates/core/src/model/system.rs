//! Processor, memory, disks, network, graphics, power and heat.
//!
//! Sizes are in bytes, rates are per second.

use super::{DeciC, Mono, Ratio, Sig, Timed};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CpuSample {
    /// Busy time of all logical processors.
    pub total: Sig<Ratio>,
    /// The part of `total` that Windows itself and drivers used.
    pub kernel: Sig<Ratio>,
    /// Interrupts and deferred procedure calls, which is work that drivers cause: of the whole PC,
    /// and of the logical processor that has the most of it.
    pub interrupts: Sig<Ratio>,
    pub interrupts_lp: Sig<Ratio>,
    /// Each logical processor, as a share of itself.
    pub per_lp: Sig<Vec<Ratio>>,
    /// Used by processes with a priority below normal. They give way to everything else.
    pub idle_prio: Timed<Ratio>,
    /// "Processor utility" of Windows. It can be above 100 %, so it is a plain share and no ratio.
    pub utility: Timed<f32>,
    pub mhz: Timed<Mhz>,
    /// The highest speed that Windows allows at the moment, as a share of the normal maximum.
    pub limit: Timed<Ratio>,
    /// Of the newest list of processes.
    pub counts: Timed<ProcCounts>,
    /// Since Windows started, including sleep.
    pub uptime_ms: u64,
}

/// How many there are on the whole PC. The idle process of Windows does not count, as in the official
/// numbers of Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcCounts {
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
}

/// The speed of the processor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mhz {
    pub value: f32,
    /// What the power management asked for. The real speed could not be measured.
    pub nominal: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemSample {
    pub total: u64,
    pub available: u64,
    /// Memory that programs reserved, and how much they can reserve: memory plus page files.
    pub commit: Sig<u64>,
    pub commit_limit: Sig<u64>,
    /// Read operations from the disk because something was not in memory.
    pub page_reads: Sig<f32>,
    /// Pages moved between memory and disk, in both directions.
    pub pages: Sig<f32>,
    pub composition: Timed<MemParts>,
    /// What the compressed memory takes up.
    pub compressed: Timed<u64>,
    pub paged_pool: Sig<u64>,
    pub nonpaged_pool: Sig<u64>,
}

/// The parts of the memory that no program uses right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemParts {
    pub standby: u64,
    pub modified: u64,
    pub free: u64,
}

/// A physical disk. Windows can give the number of a disk that was unplugged to another one, so a
/// generation goes with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DiskId {
    pub number: u32,
    pub generation: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiskSample {
    pub id: DiskId,
    /// The disks are read one by one, because one that hangs must not hide the others.
    pub at: Mono,
    pub media: Media,
    /// No removable medium, and not connected by USB or as a memory card. Unknown counts as fixed.
    pub fixed: bool,
    pub roles: Sig<DiskRoles>,
    /// The share of the time in which the disk had something to do.
    pub active: Sig<Ratio>,
    /// Milliseconds per transfer. While none completes: how long the disk has been busy since the
    /// last one that did, so 0 for an idle disk and more and more for one that hangs.
    pub latency: Sig<f32>,
    pub read: Sig<f32>,
    pub write: Sig<f32>,
    pub read_ops: Sig<f32>,
    pub write_ops: Sig<f32>,
    /// Transfers that wait or run at the moment of the reading.
    pub queue: Sig<u32>,
    pub temp: Timed<DeciC>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Media {
    Hdd,
    Ssd,
    Unknown,
}

/// Why a disk matters to the whole PC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskRoles {
    pub windows: bool,
    pub pagefile: bool,
    /// The app in front was started from it.
    pub focus: bool,
}

impl DiskRoles {
    pub fn any(self) -> bool {
        self.windows || self.pagefile || self.focus
    }
}

/// A drive with a letter, on a disk of this PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolumeSample {
    pub letter: char,
    /// `None` if it lies on several disks, or if that is not known.
    pub disk: Option<DiskId>,
    pub windows: bool,
    pub pagefile: bool,
    /// What this user may use. Read only for the drives with Windows or a page file; the others are
    /// `NotSupported`.
    pub free: Sig<u64>,
    pub total: Sig<u64>,
}

/// The number that Windows gives a network interface for good (its LUID).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NicId(pub u64);

/// A hardware adapter. Virtual ones are left out: with a VPN every byte would count twice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NicSample {
    pub id: NicId,
    pub rx: Sig<f32>,
    pub tx: Sig<f32>,
    pub link: Sig<LinkSpeed>,
}

/// Bits per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSpeed {
    pub rx: u64,
    pub tx: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetSample {
    /// The hardware adapter that leads to the internet, also below a VPN. `None`: there is no way to
    /// the internet.
    pub default_if: Sig<Option<NicId>>,
    pub online: Sig<bool>,
    /// The connection costs money by volume or beyond a limit.
    pub metered: Sig<bool>,
    pub tcp: Sig<TcpSample>,
}

/// TCP segments, for the whole PC.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TcpSample {
    pub sent: f32,
    pub resent: f32,
}

/// The number that Windows gives a graphics card until its driver restarts. Never store it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GpuId(pub u64);

/// A graphics card, or a processor for AI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GpuSample {
    pub id: GpuId,
    pub kind: GpuKind,
    /// The busiest engine.
    pub load: Sig<Ratio>,
    /// In the order of [`super::GpuInfo::engines`].
    pub engines: Vec<EngineLoad>,
    /// Its own memory.
    pub dedicated: Sig<u64>,
    pub dedicated_total: Sig<u64>,
    /// The part of the main memory that it uses.
    pub shared: Sig<u64>,
    pub temp: Timed<DeciC>,
    pub fan_rpm: Timed<u32>,
    /// As a share of the most it may use.
    pub power: Timed<Ratio>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuKind {
    Gpu,
    Npu,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineLoad {
    pub kind: EngineKind,
    pub load: Sig<Ratio>,
}

/// What a part of a graphics card does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EngineKind {
    /// Windows calls it "3D".
    Graphics,
    Compute,
    Copy,
    VideoDecode,
    VideoEncode,
    VideoProcessing,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThermalSample {
    /// The lowest limit of all zones, as a share of full speed.
    pub limit: Sig<Ratio>,
    /// The reasons of all zones together, see [`Self::HEAT`] and [`Self::ELECTRICAL`].
    pub reason: Sig<u32>,
    pub zones: Vec<ThermalZone>,
}

impl ThermalSample {
    /// Bits of `reason`.
    pub const HEAT: u32 = 1;
    pub const ELECTRICAL: u32 = 2;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThermalZone {
    pub name: Arc<str>,
    pub temp: Sig<DeciC>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerSample {
    pub mode: Sig<PowerMode>,
    pub source: Sig<PowerSource>,
}

/// The power mode that is in effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerMode {
    Saver,
    BetterBattery,
    Balanced,
    HighPerformance,
    MaxPerformance,
    Game,
    MixedReality,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerSource {
    pub on_ac: bool,
    /// How full it is. `None`: the PC has no battery.
    pub battery: Option<Sig<Ratio>>,
}
