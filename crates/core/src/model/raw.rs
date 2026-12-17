//! What the collectors read, before anything is calculated.
//!
//! A collector copies what its source says and adds the time. Rates, shares and names are made in
//! [`crate::derive`]. So the formulas are in one place, and a test or the simulation can feed them
//! with numbers of its own.
//!
//! Counters go on from the start of Windows, of the process or of the device. Where a field is only
//! 32 bits wide, the counter starts again at 0 after its highest value.

use super::{
    CollectorCost, DeciC, DiskId, EngineKind, GpuId, GpuKind, Identity, IoTotals, LinkSpeed, Media,
    Mono, NicId, PowerMode, PowerSource, ProcClass, ProcId, ProcSlow, Proto, SecurityList,
    ServiceLink, ServiceStart, ServiceState, SessionRow, Sig, SignalId, SysEvent, TcpState, Ticks,
    Why, WindowFlags,
};
use std::{net::SocketAddr, sync::Arc};

/// One reading of one source.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading<T> {
    /// When the source answered, not when it was asked.
    pub at: Mono,
    pub data: Result<T, Why>,
}

/// `None`: the source was not read since the last time.
pub type New<T> = Option<Reading<T>>;

/// Everything that came in since the snapshot before. Each field has one collector that fills it.
///
/// The default is that nothing is new. What a field held before is kept by the
/// [`crate::derive::Deriver`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawTick {
    /// The calendar clock: 100 ns units since 1601, UTC.
    pub filetime: u64,

    pub cpu: New<RawCpu>,
    pub mem: New<RawMem>,
    pub procs: New<Arc<RawProcs>>,
    /// Whether the disk counters in [`RawProc::disk`] are right on this version of Windows.
    pub disk_counters: New<bool>,

    /// Which disks there are.
    pub disk_list: New<Vec<RawDisk>>,
    /// Each disk is read on its own, so that one that hangs does not stop the others.
    pub disks: Vec<(DiskId, Reading<RawDiskCounters>)>,
    pub disk_temps: New<Vec<(DiskId, Sig<DeciC>)>>,
    pub volumes: New<Vec<RawVolume>>,
    pub space: New<Vec<RawSpace>>,

    pub nics: New<Vec<RawNic>>,
    pub tcp: New<RawTcp>,
    /// The adapter that leads to the internet; `Ok(None)` if none does.
    pub route: New<Option<NicId>>,
    pub online: New<bool>,
    pub metered: New<bool>,

    pub gpus: New<Vec<RawGpu>>,
    pub gpu_sensors: New<Vec<RawGpuSensors>>,
    pub gpu_procs: New<Vec<RawGpuProc>>,
    pub gpu_proc_mem: New<Vec<RawGpuProcMem>>,

    /// One entry for each logical processor.
    pub processor_power: New<Vec<RawProcessorPower>>,
    pub thermal_zones: New<Vec<RawThermalZone>>,
    pub page_counters: New<RawPageCounters>,
    pub power_mode: New<PowerMode>,
    pub power_source: New<PowerSource>,

    pub windows: New<RawWindows>,
    pub front: New<RawFront>,
    pub sessions: New<Vec<SessionRow>>,
    /// When the own user signed in, on the clock of [`ProcId::start`].
    pub signin: New<u64>,
    pub services: New<Vec<RawService>>,
    pub restart_pending: New<bool>,
    pub ports: New<Vec<RawPort>>,
    pub security: New<SecurityList>,

    /// New since the last time, in any order.
    pub events: Vec<SysEvent>,
    /// For each signal that comes from the event log: whether the log can be read.
    pub event_sources: Vec<(SignalId, Sig<()>)>,

    /// Processes that were looked at for the first time, or again.
    pub identities: Vec<(ProcId, Arc<Identity>)>,
    pub columns: Vec<(ProcId, Arc<ProcSlow>)>,

    /// What the optional service measured.
    pub extra: New<RawExtra>,
    pub service: Option<ServiceLink>,

    /// The collectors that ran.
    pub health: Vec<CollectorCost>,
}

impl RawTick {
    /// Adds what came in later. A newer reading replaces an older one of the same source.
    pub fn absorb(&mut self, newer: Self) {
        macro_rules! replace {
            ($($field:ident)*) => {
                $(if newer.$field.is_some() {
                    self.$field = newer.$field;
                })*
            };
        }
        macro_rules! append {
            ($($field:ident)*) => {
                $(self.$field.extend(newer.$field);)*
            };
        }
        // The clock can be set back, so the later time is not always the newer one.
        if newer.filetime != 0 {
            self.filetime = newer.filetime;
        }
        replace! {
            cpu mem procs disk_counters disk_list disk_temps volumes space nics tcp route online
            metered gpus gpu_sensors gpu_procs gpu_proc_mem processor_power thermal_zones
            page_counters power_mode power_source windows front sessions signin services
            restart_pending ports security extra service
        }
        append! { events identities columns }
        newest(&mut self.disks, newer.disks, |disk| disk.0);
        newest(&mut self.event_sources, newer.event_sources, |log| log.0);
        newest(&mut self.health, newer.health, |cost| {
            (cost.collector, cost.device)
        });
    }
}

/// Puts each newer entry in the place of the older one with the same key.
fn newest<T, K: PartialEq>(list: &mut Vec<T>, newer: Vec<T>, key: impl Fn(&T) -> K) {
    for entry in newer {
        match list.iter_mut().find(|old| key(old) == key(&entry)) {
            Some(old) => *old = entry,
            None => list.push(entry),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawCpu {
    /// In the order of the processor groups and of the numbers in them.
    pub per_lp: Vec<RawLp>,
}

/// The time that one logical processor spent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawLp {
    pub idle: Ticks,
    /// In Windows, including idle time, interrupts and deferred procedure calls.
    pub kernel: Ticks,
    /// In programs.
    pub user: Ticks,
    /// In deferred procedure calls: work that drivers put off from an interrupt.
    pub dpc: Ticks,
    pub interrupt: Ticks,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawMem {
    /// Bytes.
    pub total: u64,
    pub available: u64,
    pub commit: Sig<u64>,
    pub commit_limit: Sig<u64>,
    pub paged_pool: Sig<u64>,
    pub nonpaged_pool: Sig<u64>,
    pub paging: Sig<RawPaging>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawPaging {
    /// Read operations. One can bring in several pages.
    pub read_ops: u32,
    pub pages_read: u32,
    pub pages_written: u32,
}

/// All processes at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawProcs {
    /// Without the idle process.
    pub rows: Vec<RawProc>,
    /// Cycles in which the processors had nothing to do, all together.
    pub idle_cycles: u64,
    /// Windows numbers the processes in the order in which they start. This is the highest number
    /// in the list, or `None` if this version of Windows does not tell.
    pub last_number: Option<u64>,
    /// Since when [`RawProc::busiest_thread`] counts: the time of the list before.
    pub threads_since: Option<Mono>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawProc {
    pub id: ProcId,
    /// Nothing says that this number still belongs to the parent.
    pub parent_pid: u32,
    /// The file name, without a path.
    pub name: Arc<str>,
    pub class: ProcClass,
    pub session: u32,
    pub base_priority: i8,
    pub threads: u32,
    pub handles: u32,
    pub cycles: u64,
    pub user: Ticks,
    pub kernel: Ticks,
    /// What the busiest of its threads used since [`RawProcs::threads_since`]. `None`: the threads
    /// were not compared, because this is the first list with them.
    pub busiest_thread: Option<Ticks>,
    /// All its threads are stopped.
    pub suspended: bool,
    /// Bytes.
    pub ws: u64,
    pub ws_private: u64,
    pub ws_peak: u64,
    pub commit: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub faults: u32,
    pub hard_faults: u32,
    pub io: IoTotals,
    pub disk: Sig<RawTransfer>,
    pub job: Sig<u32>,
}

/// Bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawTransfer {
    pub read: u64,
    pub write: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawDisk {
    pub id: DiskId,
    pub media: Media,
    pub fixed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawDiskCounters {
    pub bytes: RawTransfer,
    pub read_ops: u32,
    pub write_ops: u32,
    /// The time that all transfers took together. Transfers that run at once add up.
    pub read_time: Ticks,
    pub write_time: Ticks,
    /// The time in which nothing was to do.
    pub idle_time: Ticks,
    /// The clock of the disk driver at this reading. All shares of time refer to it.
    pub query_time: Ticks,
    /// Transfers that wait or run.
    pub queue: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawVolume {
    pub letter: char,
    /// The disks that it lies on; empty if that is not known.
    pub disks: Vec<DiskId>,
    pub windows: bool,
    pub pagefile: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawSpace {
    pub letter: char,
    /// Bytes that this user may use.
    pub free: Sig<u64>,
    pub total: Sig<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawNic {
    pub id: NicId,
    /// Bytes.
    pub rx: u64,
    pub tx: u64,
    pub link: Sig<LinkSpeed>,
}

/// TCP over IPv4 and over IPv6.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawTcp {
    pub v4: RawSegments,
    pub v6: RawSegments,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawSegments {
    pub sent: u64,
    pub resent: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawGpu {
    pub id: GpuId,
    pub kind: GpuKind,
    pub engines: Vec<RawEngine>,
    pub memory: Sig<RawGpuMem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawEngine {
    pub kind: EngineKind,
    /// How long it has been busy.
    pub running: Sig<Ticks>,
}

/// Bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawGpuMem {
    pub dedicated: u64,
    pub dedicated_total: u64,
    pub shared: u64,
}

/// As the driver says it. Many drivers leave a field at 0 when they do not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawGpuSensors {
    pub id: GpuId,
    /// Tenths of a degree Celsius.
    pub temp: u32,
    pub fan_rpm: u32,
    /// Tenths of a percent of the most that it may use.
    pub power: u32,
}

/// One process on one engine of a graphics card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawGpuProc {
    pub pid: u32,
    pub gpu: GpuId,
    pub engine: u32,
    pub kind: EngineKind,
    pub running: Ticks,
    /// The clock of the counter at this reading.
    pub clock: Ticks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawGpuProcMem {
    pub pid: u32,
    pub gpu: GpuId,
    /// Bytes.
    pub dedicated: u64,
    pub shared: u64,
}

/// The power management of one logical processor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawProcessorPower {
    pub max_mhz: u32,
    /// What is allowed at the moment.
    pub limit_mhz: u32,
    /// What was asked for. It is not the real speed.
    pub current_mhz: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawThermalZone {
    pub name: Arc<str>,
    /// The speed that it allows, in percent.
    pub limit_percent: Sig<u32>,
    /// The bits of [`super::ThermalSample::reason`].
    pub reason: Sig<u32>,
    /// Tenths of a kelvin. Many PCs give one number that never changes.
    pub temp: Sig<u32>,
}

/// Windows calculates these between two readings of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawPageCounters {
    /// Percent. Both can be above 100.
    pub utility: Sig<f32>,
    /// The speed compared with the base speed of the processor.
    pub performance: Sig<f32>,
    pub memory: Sig<super::MemParts>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawWindows {
    pub tops: Vec<RawTopWindow>,
    pub hung: Vec<RawHungWindow>,
}

/// Which app the user works with. It is also read alone, because that costs next to nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawFront {
    /// The process of the window in front. `None`: the desktop, the taskbar, or nothing.
    pub pid: Option<u32>,
    /// Only while Tasklumen itself is in front: the process of the next window below it.
    pub below: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawTopWindow {
    pub hwnd: isize,
    /// The app behind the window. For a packaged app this is not the process of the frame.
    pub pid: u32,
    pub title: Arc<str>,
    pub flags: WindowFlags,
    /// The name that Windows groups windows on the taskbar by, if this window has one of its own.
    pub app_id: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawHungWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub debugged: Sig<bool>,
    pub minimized: bool,
}

/// Like [`super::ServiceRow`], with a bare process number.
#[derive(Clone, Debug, PartialEq)]
pub struct RawService {
    pub name: Arc<str>,
    pub display_name: Arc<str>,
    pub state: ServiceState,
    /// 0 if it does not run.
    pub pid: u32,
    pub shared: bool,
    pub per_user: bool,
    pub start: Sig<ServiceStart>,
    pub host_group: Sig<Arc<str>>,
    pub description: Sig<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawPort {
    pub proto: Proto,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub state: Option<TcpState>,
    pub pid: u32,
    /// When it was opened, on the clock of [`ProcId::start`]. A process that started later cannot
    /// be the owner.
    pub opened: Option<u64>,
    /// The service that opened it, by the name that Windows uses.
    pub service: Option<Arc<str>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawExtra {
    /// Processes without traffic can be left out.
    pub procs: Vec<RawExtraProc>,
    /// More than 0: the numbers are too low.
    pub lost_events: u32,
}

/// Bytes since the service began to count for Tasklumen. `None`: it does not count this now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawExtraProc {
    pub id: ProcId,
    pub net_rx: Option<u64>,
    pub net_tx: Option<u64>,
    pub disk_read: Option<u64>,
    pub disk_write: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Collector, CollectorState};

    #[test]
    fn newer_readings_win_and_nothing_gets_lost() {
        let disk = |number| DiskId {
            number,
            generation: 1,
        };
        let counters = |at, queue| Reading {
            at: Mono(at),
            data: Ok(RawDiskCounters {
                queue,
                ..Default::default()
            }),
        };
        let online = |at, data| Some(Reading { at: Mono(at), data });
        let cost = |collector, stretched| CollectorCost {
            collector,
            device: None,
            cost_ms: Sig::Value(1.),
            stretched,
            state: CollectorState::Working,
            error: None,
        };
        let event = |event_id| SysEvent {
            signal: SignalId::EvUpdate,
            event_id,
            at: Mono(1),
            unix_s: 0,
            link: None,
        };
        let mut tick = RawTick {
            filetime: 10,
            online: online(1, Ok(true)),
            metered: online(1, Ok(true)),
            disks: vec![(disk(0), counters(1, 1)), (disk(1), counters(1, 1))],
            events: vec![event(43)],
            health: vec![cost(Collector::Cpu, 1), cost(Collector::Gpu, 1)],
            ..Default::default()
        };
        tick.absorb(RawTick {
            filetime: 20,
            online: online(2, Err(Why::SourceFailed)),
            disks: vec![(disk(1), counters(2, 9)), (disk(2), counters(2, 9))],
            events: vec![event(19)],
            health: vec![cost(Collector::Gpu, 4)],
            ..Default::default()
        });
        let expected = RawTick {
            filetime: 20,
            online: online(2, Err(Why::SourceFailed)),
            metered: online(1, Ok(true)),
            disks: vec![
                (disk(0), counters(1, 1)),
                (disk(1), counters(2, 9)),
                (disk(2), counters(2, 9)),
            ],
            events: vec![event(43), event(19)],
            health: vec![cost(Collector::Cpu, 1), cost(Collector::Gpu, 4)],
            ..Default::default()
        };
        assert_eq!(tick, expected);
    }
}
