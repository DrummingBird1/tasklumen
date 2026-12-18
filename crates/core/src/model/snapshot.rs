//! Everything that is known about the PC at one moment.

use super::{
    AppTable, CpuSample, DiskSample, GpuSample, MemSample, Mono, NetSample, NicSample, PortRow,
    PowerSample, ProcRow, ProcSnapshot, Sec, ServiceRow, SessionRow, Sig, SignalId, SysEvent,
    ThermalSample, VolumeSample, Why, WindowSample,
};
use crate::rules::Verdict;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// It never changes once it is made. Whoever wants news takes the next one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// 1 for the first one, then one more each time.
    pub seq: u64,
    /// When it was begun. A part whose time is not before this one was read for this snapshot.
    pub at: Mono,
    /// Seconds since 1970, UTC.
    pub unix_s: i64,
    pub cpu: Sec<CpuSample>,
    pub mem: Sec<MemSample>,
    pub disks: Sec<Vec<DiskSample>>,
    pub vols: Sec<Vec<VolumeSample>>,
    pub nics: Sec<Vec<NicSample>>,
    pub net: Sec<NetSample>,
    /// Graphics cards, and processors for AI.
    pub gpus: Sec<Vec<GpuSample>>,
    pub power: Sec<PowerSample>,
    pub thermal: Sec<ThermalSample>,
    pub procs: Sec<ProcSnapshot>,
    pub apps: Sec<AppTable>,
    pub sessions: Sec<Vec<SessionRow>>,
    /// When the user of this program signed in, on the clock of [`super::ProcId::start`].
    pub signin: Sig<u64>,
    /// The last start of Windows as the user sees it. With "fast startup" a part of Windows goes on
    /// over a shutdown, and so does its own clock.
    pub last_start: Sig<Mono>,
    pub services: Sec<Vec<ServiceRow>>,
    pub windows: Sec<WindowSample>,
    /// Only while somebody looks at it.
    pub ports: Option<Sec<Vec<PortRow>>>,
    /// Windows waits for a restart to finish an update.
    pub restart_pending: Sig<bool>,
    /// Oldest first, as far back as the rules look.
    pub events: Vec<SysEvent>,
    pub caps: Caps,
    pub self_cost: SelfCost,
    /// What the rules say about this snapshot.
    pub verdict: Option<Arc<Verdict>>,
}

impl Snapshot {
    /// A snapshot in which everything is missing for the same reason.
    pub fn empty(seq: u64, at: Mono, unix_s: i64, why: Why) -> Self {
        Self {
            seq,
            at,
            unix_s,
            cpu: Sec::missing(at, why),
            mem: Sec::missing(at, why),
            disks: Sec::missing(at, why),
            vols: Sec::missing(at, why),
            nics: Sec::missing(at, why),
            net: Sec::missing(at, why),
            gpus: Sec::missing(at, why),
            power: Sec::missing(at, why),
            thermal: Sec::missing(at, why),
            procs: Sec::missing(at, why),
            apps: Sec::missing(at, why),
            sessions: Sec::missing(at, why),
            signin: Sig::Unavailable(why),
            last_start: Sig::Unavailable(why),
            services: Sec::missing(at, why),
            windows: Sec::missing(at, why),
            ports: None,
            restart_pending: Sig::Unavailable(why),
            events: Vec::new(),
            caps: Caps::unknown(),
            self_cost: SelfCost::default(),
            verdict: None,
        }
    }

    /// Whether there is a value for this signal, and if not, why. Of a list, such as the disks, one
    /// entry with a value is enough.
    pub fn signal(&self, id: SignalId) -> Sig<()> {
        use SignalId as S;
        let disks = |value: fn(&DiskSample) -> Sig<()>| {
            self.disks.read(|disks| any(disks.iter().map(value)))
        };
        let vols = |value: fn(&VolumeSample) -> Sig<()>| {
            self.vols.read(|vols| any(vols.iter().map(value)))
        };
        let nics =
            |value: fn(&NicSample) -> Sig<()>| self.nics.read(|nics| any(nics.iter().map(value)));
        let gpus =
            |value: fn(&GpuSample) -> Sig<()>| self.gpus.read(|gpus| any(gpus.iter().map(value)));
        let procs = |value: fn(&ProcRow) -> Sig<()>| {
            self.procs.read(|procs| any(procs.rows.iter().map(value)))
        };
        let event = |id| {
            let closed = self.caps.closed_events.iter().find(|(ev, _)| *ev == id);
            closed.map_or(PRESENT, |(_, why)| Sig::Unavailable(*why))
        };
        match id {
            S::CpuTotal => self.cpu.read(|cpu| known(&cpu.total)),
            S::CpuPerLp => self.cpu.read(|cpu| known(&cpu.per_lp)),
            S::CpuInterrupts => self.cpu.read(|cpu| known(&cpu.interrupts)),
            S::CpuIdlePrio => self.cpu.read(|cpu| known(&cpu.idle_prio.val)),
            S::CpuLimit => self.cpu.read(|cpu| known(&cpu.limit.val)),
            S::CpuSpeed => self.cpu.read(|cpu| known(&cpu.mhz.val)),

            S::MemTotal | S::MemAvailable => known(&self.mem.data),
            S::MemCommit => self.mem.read(|mem| known(&mem.commit)),
            S::MemCommitLimit => self.mem.read(|mem| known(&mem.commit_limit)),
            S::MemPageReads => self.mem.read(|mem| known(&mem.page_reads)),
            S::MemPages => self.mem.read(|mem| known(&mem.pages)),
            S::MemComposition => self.mem.read(|mem| known(&mem.composition.val)),

            S::DiskActive => disks(|disk| known(&disk.active)),
            S::DiskLatency => disks(|disk| known(&disk.latency)),
            S::DiskRead => disks(|disk| known(&disk.read)),
            S::DiskWrite => disks(|disk| known(&disk.write)),
            S::DiskReadOps => disks(|disk| known(&disk.read_ops)),
            S::DiskWriteOps => disks(|disk| known(&disk.write_ops)),
            S::DiskQueue => disks(|disk| known(&disk.queue)),
            S::DiskMedia | S::DiskFixed => disks(|_| PRESENT),
            S::DiskRoles => disks(|disk| known(&disk.roles)),
            S::DiskTemp => disks(|disk| known(&disk.temp.val)),

            S::VolMap => vols(|_| PRESENT),
            S::VolFree => vols(|vol| known(&vol.free)),
            S::VolTotal => vols(|vol| known(&vol.total)),

            S::NicRx => nics(|nic| known(&nic.rx)),
            S::NicTx => nics(|nic| known(&nic.tx)),
            S::NicLink => nics(|nic| known(&nic.link)),
            S::NicDefault => self.net.read(|net| known(&net.default_if)),
            S::TcpSent | S::TcpResent => self.net.read(|net| known(&net.tcp)),
            S::NetOnline => self.net.read(|net| known(&net.online)),
            S::NetMetered => self.net.read(|net| known(&net.metered)),

            S::GpuLoad => gpus(|gpu| known(&gpu.load)),
            S::GpuDedicated => gpus(|gpu| known(&gpu.dedicated)),
            S::GpuDedicatedTotal => gpus(|gpu| known(&gpu.dedicated_total)),
            S::GpuTemp => gpus(|gpu| known(&gpu.temp.val)),
            S::GpuFan => gpus(|gpu| known(&gpu.fan_rpm.val)),
            S::GpuPower => gpus(|gpu| known(&gpu.power.val)),

            S::ThermalLimit => self.thermal.read(|thermal| known(&thermal.limit)),
            S::ThermalReason => self.thermal.read(|thermal| known(&thermal.reason)),
            S::PowerMode => self.power.read(|power| known(&power.mode)),
            S::PowerSource => self.power.read(|power| known(&power.source)),

            S::SessionSignin => known(&self.signin),
            S::SessionLastStart => known(&self.last_start),
            S::UpdateRestartPending => known(&self.restart_pending),

            S::ProcList
            | S::ProcStarted
            | S::ProcWsPrivate
            | S::ProcCommit
            | S::ProcHandles
            | S::ProcThreads => known(&self.procs.data),
            S::ProcCpu => procs(|row| known(&row.cpu)),
            S::ProcMaxThreadCpu => procs(|row| known(&row.max_thread_cpu)),
            S::ProcIo => procs(|row| known(&row.io_rate)),
            S::ProcDisk => procs(|row| known(&row.disk)),
            S::ProcNet => procs(|row| known(&row.net)),
            S::ProcGpu => procs(|row| known(&row.gpu)),

            S::WinHung => known(&self.windows.data),
            S::WinFocus => self
                .windows
                .read(|windows| Sig::from_option(windows.focus.map(|_| ()), Why::NotSampledYet)),
            S::SvcPids => known(&self.services.data),

            S::EvUpdate | S::EvDefender | S::EvLowCommit | S::EvFwLimit | S::EvThermal => event(id),
        }
    }
}

const PRESENT: Sig<()> = Sig::Value(());

fn known<T>(value: &Sig<T>) -> Sig<()> {
    value.as_ref().map(|_| ())
}

/// An empty list means that this PC has no such hardware.
fn any(values: impl Iterator<Item = Sig<()>>) -> Sig<()> {
    values
        .reduce(|one, other| match (one, other) {
            (Sig::Unavailable(a), Sig::Unavailable(b)) => Sig::Unavailable(a.more_useful(b)),
            _ => PRESENT,
        })
        .unwrap_or(Sig::Unavailable(Why::NotSupported))
}

/// Which of the optional sources this PC has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caps {
    /// Whether the disk counters that Windows keeps for each process are right. A test finds that
    /// out once for every version of Windows.
    pub disk_counters: Sig<bool>,
    pub service: ServiceLink,
    /// The events that cannot be read, and why.
    pub closed_events: Vec<(SignalId, Why)>,
}

impl Caps {
    /// Before anybody has looked.
    pub fn unknown() -> Self {
        Self {
            disk_counters: Sig::Unavailable(Why::NotSampledYet),
            service: ServiceLink::NotInstalled,
            closed_events: SignalId::EVENTS
                .iter()
                .map(|id| (*id, Why::NotSampledYet))
                .collect(),
        }
    }
}

/// The connection to the optional service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceLink {
    #[default]
    NotInstalled,
    /// It is there, but nobody needs it at the moment.
    NotNeeded,
    Connected,
    Failed,
}

/// What Tasklumen itself costs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelfCost {
    pub collectors: Vec<CollectorCost>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollectorCost {
    pub collector: Collector,
    /// Devices that are read one by one have an entry each: the number of the disk, or the id of
    /// the graphics card. So has each kind of question.
    pub device: Option<u64>,
    /// Processor time of one run in milliseconds.
    pub cost_ms: Sig<f32>,
    /// It runs this many times less often than planned, because it costs too much; 1 is as planned.
    pub stretched: u32,
    pub state: CollectorState,
    /// The number that Windows gave to the last error, if it did not work the last time.
    pub error: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectorState {
    Working,
    /// It failed this many times in a row and will be tried again.
    Retrying(u32),
    /// Windows or a driver has not answered for a long time. The rest goes on without it.
    Stuck,
    /// It has a mistake, so it is not called again before the next start of the program.
    Off,
}

/// A part of the program that reads one source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Collector {
    Cpu,
    Memory,
    Processes,
    Disks,
    DiskSensors,
    Volumes,
    /// Network adapters, TCP, and the adapter that leads to the internet.
    Network,
    /// Whether the internet can be reached, and whether the connection costs money.
    Internet,
    Gpu,
    GpuSensors,
    GpuProcesses,
    Limits,
    PageCounters,
    Windows,
    Power,
    Sessions,
    Services,
    Security,
    Events,
    UpdateState,
    Identity,
    Columns,
    Ports,
    /// The names and sizes of the hardware.
    Hardware,
    /// The test whether the disk counters of this version of Windows are right.
    SelfTest,
    /// What somebody asked for once.
    Questions,
    /// The optional service.
    Service,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_any_reading_every_signal_says_why() {
        let empty = Snapshot::empty(1, Mono(5), 0, Why::Paused);
        for id in SignalId::ALL {
            let why = if SignalId::EVENTS.contains(id) {
                Why::NotSampledYet
            } else {
                Why::Paused
            };
            assert_eq!(empty.signal(*id), Sig::Unavailable(why), "{id}");
        }
    }

    #[test]
    fn one_device_with_a_value_is_enough() {
        let denied = Sig::Unavailable(Why::AccessDenied);
        let failed = Sig::Unavailable(Why::SourceFailed);
        assert_eq!(any([failed, denied].into_iter()), denied);
        assert_eq!(any([denied, PRESENT, failed].into_iter()), PRESENT);
        assert_eq!(any([].into_iter()), Sig::Unavailable(Why::NotSupported));
    }
}
