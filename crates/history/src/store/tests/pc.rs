//! A PC for the tests. The test sets its clocks and everything that it measures.

use tasklumen_core::{
    model::{
        AppGroup, AppKey, AppKind, Cadence, CpuSample, DiskId, DiskSample, GroupId, GroupSum,
        IoTotals, Media, MemSample, Mono, NetRate, NetSample, NicId, NicSample, ProcClass, ProcId,
        ProcList, ProcRow, ProcState, Ratio, Sec, Section, Sig, Snapshot, Sum, Ticks, Timed, Title,
        Why,
    },
    rules::{
        Arg, ArgName, Args, Confidence, Finding, RuleId, Slot, VariantId, Verdict, VerdictState,
    },
};

/// What one app does from now on.
#[derive(Clone, Debug)]
pub(super) struct Load {
    /// The name of its file.
    pub(super) name: String,
    /// Of the whole PC.
    pub(super) cpu: f32,
    pub(super) memory: u64,
    /// Bytes per second.
    pub(super) io: f32,
    pub(super) net: f32,
    /// What Windows counted for its process.
    ticks: u64,
    bytes: f64,
}

impl Load {
    pub(super) fn new(name: &str, cpu: f32) -> Self {
        Self {
            name: name.into(),
            cpu,
            memory: 100 << 20,
            io: 0.,
            net: 0.,
            ticks: 0,
            bytes: 0.,
        }
    }

    pub(super) fn key(&self) -> AppKey {
        AppKey::of_program(None, &self.name)
    }
}

pub(super) struct Pc {
    pub(super) mono_ms: u64,
    pub(super) unix_ms: i64,
    /// `None`: it cannot be read.
    pub(super) cpu: Option<f32>,
    pub(super) low: Option<f32>,
    /// Activity, milliseconds per transfer, transfers per second.
    pub(super) disk: (f32, f32, f32),
    pub(super) received: f32,
    pub(super) apps: Vec<Load>,
    /// The list of processes is read only so often, in milliseconds.
    pub(super) sweep_ms: u64,
    swept_ms: u64,
    seq: u64,
}

const CPUS: f64 = 4.;

impl Pc {
    /// It runs for an hour already.
    pub(super) fn new(unix_s: i64) -> Self {
        Self {
            mono_ms: 3_600_000,
            unix_ms: unix_s * 1000,
            cpu: Some(0.),
            low: Some(0.),
            disk: (0., 0., 0.),
            received: 0.,
            apps: Vec::new(),
            sweep_ms: 1000,
            swept_ms: 0,
            seq: 0,
        }
    }

    pub(super) fn second(&self) -> i64 {
        self.unix_ms.div_euclid(1000)
    }

    /// Time passes, and nobody looks.
    pub(super) fn wait(&mut self, ms: u64) {
        self.mono_ms += ms;
        self.unix_ms += ms as i64;
        for app in &mut self.apps {
            let seconds = ms as f64 / 1000.;
            app.ticks += (f64::from(app.cpu) * CPUS * seconds * 1e7) as u64;
            app.bytes += f64::from(app.io) * seconds;
        }
    }

    /// It was switched off for so long, and then Windows started again.
    pub(super) fn off(&mut self, seconds: i64) {
        self.unix_ms += seconds * 1000;
        self.mono_ms = 60_000;
        self.swept_ms = 0;
        for app in &mut self.apps {
            (app.ticks, app.bytes) = (0, 0.);
        }
    }

    /// The first look after a start: there are no rates yet.
    pub(super) fn first(&mut self) -> Snapshot {
        let mut snapshot = self.look();
        if let Some(cpu) = snapshot.cpu.get() {
            let mut cpu = cpu.clone();
            cpu.total = Sig::Unavailable(Why::NotSampledYet);
            snapshot.cpu = Sec::new(snapshot.at, cpu);
        }
        snapshot
    }

    /// Time passes, and then everything is read.
    pub(super) fn after(&mut self, ms: u64) -> Snapshot {
        self.wait(ms);
        self.look()
    }

    fn look(&mut self) -> Snapshot {
        self.seq += 1;
        let at = Mono(self.mono_ms);
        let mut snapshot = Snapshot::empty(self.seq, at, self.second(), Why::NotSupported);
        snapshot.cpu = Sec::new(at, self.processor(at));
        snapshot.mem = Sec::new(at, memory(at));
        snapshot.disks = Sec::new(at, vec![self.disk(at)]);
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
            metered: Sig::Value(true),
            tcp: Sig::Unavailable(Why::SourceFailed),
        };
        snapshot.net = Sec::new(at, net);
        snapshot.last_start = Sig::Value(Mono(0));

        if self.swept_ms > 0 && self.mono_ms - self.swept_ms < self.sweep_ms {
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

    fn processor(&self, at: Mono) -> CpuSample {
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
        }
    }

    fn disk(&self, at: Mono) -> DiskSample {
        let (active, latency, transfers) = self.disk;
        DiskSample {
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
        }
    }
}

fn share(share: Option<f32>) -> Sig<Ratio> {
    let share = share.map(|share| Ratio::try_from(share).unwrap());
    Sig::from_option(share, Why::SourceFailed)
}

fn memory(at: Mono) -> MemSample {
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
        name: app.name.as_str().into(),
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
        key: app.key(),
        kind: AppKind::App,
        section: Section::App,
        title: Title::Name(app.name.as_str().into()),
        publisher: None,
        closable: Sig::Value(true),
        provisional: false,
        lead,
        members: vec![lead],
        windows: vec![super::PRIVATE_TEXT.into()],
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

/// A headline that names this app.
pub(super) fn headline(app: &str) -> Verdict {
    let args = Args::from([
        (
            ArgName::App,
            Arg::App {
                group: GroupId(1),
                key: AppKey::of_program(None, app),
                title: Title::Name(app.into()),
            },
        ),
        (
            ArgName::Share,
            Arg::Share(Ratio::try_from(0.625_f32).unwrap()),
        ),
    ]);
    Verdict {
        state: VerdictState::Finding,
        headline: Some(Finding {
            rule: RuleId::R02,
            variant: VariantId::CpuNamed,
            args,
            subject: None,
            evidence: Default::default(),
            score: 41.3,
            confidence: Confidence::High,
            slot: Slot::Headline,
            action: None,
            since: Mono(0),
        }),
        ..Verdict::checking()
    }
}
