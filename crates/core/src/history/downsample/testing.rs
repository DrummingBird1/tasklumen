//! A PC for the tests. The test sets its clocks and everything that it measures.

use crate::{
    model::{
        AppGroup, AppKey, AppKind, Cadence, CpuSample, DiskId, DiskSample, GroupId, GroupSum,
        IoTotals, Media, MemSample, Mono, NetRate, NetSample, NicId, NicSample, ProcClass, ProcId,
        ProcList, ProcRow, ProcState, Ratio, Sec, Section, Sig, Snapshot, Sum, Ticks, Timed, Title,
        Why,
    },
    rules::{Frame, Verdict},
};

/// What one app does from now on.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::history) struct Load {
    /// The name of its file.
    pub(in crate::history) name: &'static str,
    /// Of the whole PC.
    pub(in crate::history) cpu: f32,
    pub(in crate::history) memory: u64,
    /// Bytes per second.
    pub(in crate::history) io: f32,
    pub(in crate::history) net: f32,
    /// What Windows counted for its process.
    pub(in crate::history) ticks: u64,
    pub(in crate::history) bytes: f64,
}

pub(in crate::history) struct Pc {
    pub(in crate::history) mono_ms: u64,
    pub(in crate::history) unix_ms: i64,
    pub(in crate::history) cpu: Option<f32>,
    pub(in crate::history) low: Option<f32>,
    /// Activity, milliseconds per transfer, transfers per second.
    pub(in crate::history) disk: (f32, f32, f32),
    pub(in crate::history) received: f32,
    pub(in crate::history) apps: Vec<Load>,
    /// The list of processes is read only so often, in milliseconds.
    pub(in crate::history) sweep_ms: u64,
    pub(in crate::history) metered: bool,
    swept_ms: u64,
    seq: u64,
}

const CPUS: f64 = 4.;

impl Pc {
    pub(in crate::history) fn new(mono_s: u64, unix_s: i64) -> Self {
        Self {
            mono_ms: mono_s * 1000,
            unix_ms: unix_s * 1000,
            cpu: Some(0.),
            low: Some(0.),
            disk: (0., 0., 0.),
            received: 0.,
            apps: Vec::new(),
            sweep_ms: 1000,
            metered: false,
            swept_ms: 0,
            seq: 0,
        }
    }

    pub(in crate::history) fn load(name: &'static str, cpu: f32) -> Load {
        Load {
            name,
            cpu,
            memory: 100 << 20,
            ..Load::default()
        }
    }

    /// Time passes, and nobody looks.
    pub(in crate::history) fn wait(&mut self, ms: u64) {
        self.mono_ms += ms;
        self.unix_ms += ms as i64;
        for app in &mut self.apps {
            let seconds = ms as f64 / 1000.;
            app.ticks += (f64::from(app.cpu) * CPUS * seconds * 1e7) as u64;
            app.bytes += f64::from(app.io) * seconds;
        }
    }

    /// The first look after a start or after sleep: there are no rates yet.
    pub(in crate::history) fn first(&mut self) -> Snapshot {
        let mut snapshot = self.look();
        if let Some(cpu) = snapshot.cpu.get() {
            let mut cpu = cpu.clone();
            cpu.total = Sig::Unavailable(Why::NotSampledYet);
            snapshot.cpu = Sec::new(snapshot.at, cpu);
        }
        snapshot
    }

    /// Time passes, and then everything is read.
    pub(in crate::history) fn after(&mut self, ms: u64) -> Snapshot {
        self.wait(ms);
        self.look()
    }

    /// The verdict belongs to nothing that was measured.
    pub(in crate::history) fn record(
        &mut self,
        seconds: u64,
        mut push: impl FnMut(&Frame<'_>, &Verdict),
    ) {
        for _ in 0..seconds {
            push(&Frame::from(&self.after(1000)), &Verdict::checking());
        }
    }

    fn look(&mut self) -> Snapshot {
        self.seq += 1;
        let at = Mono(self.mono_ms);
        let unix_s = self.unix_ms.div_euclid(1000);
        let mut snapshot = Snapshot::empty(self.seq, at, unix_s, Why::NotSupported);
        let share = |share: Option<f32>| {
            let share = share.map(|share| Ratio::try_from(share).unwrap());
            Sig::from_option(share, Why::SourceFailed)
        };
        snapshot.cpu = Sec::new(
            at,
            CpuSample {
                total: share(self.cpu),
                kernel: Sig::Value(Ratio::ZERO),
                interrupts: Sig::Value(Ratio::ZERO),
                interrupts_lp: Sig::Value(Ratio::ZERO),
                per_lp: Sig::Unavailable(Why::SourceFailed),
                idle_prio: Timed {
                    at,
                    val: share(self.low),
                },
                utility: Timed::missing(at, Why::Paused),
                mhz: Timed::missing(at, Why::Paused),
                limit: Timed::missing(at, Why::NotSupported),
                counts: Timed::missing(at, Why::SourceFailed),
                uptime_ms: self.mono_ms,
            },
        );
        snapshot.mem = Sec::new(
            at,
            MemSample {
                total: 16 << 30,
                available: 8 << 30,
                commit: Sig::Value(6 << 30),
                commit_limit: Sig::Value(20 << 30),
                page_reads: Sig::Value(0.),
                pages: Sig::Value(0.),
                composition: Timed::missing(at, Why::Paused),
                compressed: Timed::missing(at, Why::Paused),
                paged_pool: Sig::Unavailable(Why::SourceFailed),
                nonpaged_pool: Sig::Unavailable(Why::SourceFailed),
            },
        );
        let (active, latency, transfers) = self.disk;
        let disk = DiskSample {
            id: DiskId {
                number: 0,
                generation: 0,
            },
            at,
            media: Media::Ssd,
            fixed: true,
            roles: Sig::Unavailable(Why::NotSampledYet),
            active: share(Some(active)),
            latency: Sig::Value(latency),
            read: Sig::Value(transfers * 4096.),
            write: Sig::Value(0.),
            read_ops: Sig::Value(transfers),
            write_ops: Sig::Value(0.),
            queue: Sig::Value(0),
            temp: Timed::missing(at, Why::NotSupported),
        };
        snapshot.disks = Sec::new(at, vec![disk]);
        let nic = NicSample {
            id: NicId(1),
            rx: Sig::Value(self.received),
            tx: Sig::Value(0.),
            link: Sig::Unavailable(Why::NotSupported),
        };
        snapshot.nics = Sec::new(at, vec![nic]);
        let net = NetSample {
            default_if: Sig::Value(Some(NicId(1))),
            online: Sig::Value(true),
            metered: Sig::Value(self.metered),
            tcp: Sig::Unavailable(Why::SourceFailed),
        };
        snapshot.net = Sec::new(at, net);
        snapshot.last_start = Sig::Value(Mono(0));

        if self.mono_ms - self.swept_ms < self.sweep_ms && self.swept_ms > 0 {
            snapshot.procs.at = Mono(self.swept_ms);
            return snapshot;
        }
        self.swept_ms = self.mono_ms;
        let cadence = Cadence {
            at,
            period_ms: self.sweep_ms as u32,
        };
        let list = ProcList {
            rows: (1..).zip(&self.apps).map(process).collect(),
            ended: Vec::new(),
            period_ms: cadence.period_ms,
            missed: Sig::Value(0),
            disk: None,
            net: Some(cadence),
            gpu: None,
        };
        snapshot.procs = Sec::new(at, list.into());
        let groups: Vec<_> = (1..).zip(&self.apps).map(group).collect();
        snapshot.apps = Sec::new(at, groups.into());
        snapshot
    }
}

fn process((number, app): (u32, &Load)) -> ProcRow {
    let unknown = Why::SourceFailed;
    ProcRow {
        id: ProcId {
            pid: number * 4 + 1000,
            start: 1,
        },
        parent: None,
        name: app.name.into(),
        class: ProcClass::Program,
        session: 1,
        group: GroupId(number),
        cpu: Sig::Value(Ratio::try_from(app.cpu).unwrap()),
        cpu_utility: Sig::Unavailable(unknown),
        cpu_time: Ticks(app.ticks),
        cycles: 0,
        max_thread_cpu: Sig::Unavailable(unknown),
        ws: app.memory,
        ws_private: app.memory,
        ws_peak: app.memory,
        ws_delta: Sig::Unavailable(unknown),
        commit: app.memory,
        paged_pool: 0,
        nonpaged_pool: 0,
        faults: 0,
        faults_delta: Sig::Unavailable(unknown),
        hard_faults: Sig::Unavailable(unknown),
        priority: 8,
        threads: 1,
        handles: 1,
        io: IoTotals {
            read: app.bytes as u64,
            ..IoTotals::default()
        },
        io_rate: Sig::Unavailable(unknown),
        disk: Sig::Unavailable(unknown),
        net: Sig::Unavailable(unknown),
        gpu: Sig::Unavailable(unknown),
        gpu_mem: Sig::Unavailable(unknown),
        state: ProcState::Running,
        eco: Sig::Unavailable(unknown),
        critical: Sig::Unavailable(unknown),
        job: Sig::Unavailable(unknown),
        slow: None,
    }
}

fn group((number, app): (u32, &Load)) -> AppGroup {
    fn whole<T>(value: T) -> Sum<T> {
        Sum {
            value: Sig::Value(value),
            partial: false,
        }
    }
    fn missing<T>() -> Sum<T> {
        Sum {
            value: Sig::Unavailable(Why::Paused),
            partial: false,
        }
    }
    let lead = process((number, app)).id;
    AppGroup {
        id: GroupId(number),
        key: AppKey::of_program(None, app.name),
        kind: AppKind::App,
        section: Section::App,
        title: Title::Name(app.name.into()),
        publisher: None,
        closable: Sig::Value(true),
        provisional: false,
        lead,
        members: vec![lead],
        windows: vec!["private text".into()],
        sum: GroupSum {
            cpu: whole(Ratio::try_from(app.cpu).unwrap()),
            ws_private: app.memory,
            commit: app.memory,
            io: whole(app.io),
            disk: missing(),
            net: whole(NetRate {
                rx: app.net,
                tx: 0.,
            }),
            gpu: missing(),
            threads: 1,
            handles: 1,
        },
    }
}
