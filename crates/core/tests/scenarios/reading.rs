//! Makes the snapshots of a PC that was made by hand.

use super::pc::{App, COUNTED, Disk, Gpu, MB, Pc, Proc, filetime, ratio};
use tasklumen_core::model::{
    AppGroup, AppKind, AppTable, Cadence, Caps, CpuSample, DeciC, DiskId, DiskRoles, DiskSample,
    EngineKind, FocusApp, GpuId, GpuSample, GpuUse, GroupId, GroupSum, HungWindow, IoRate,
    IoTotals, Media, MemSample, Mono, NetRate, NetSample, NicId, NicSample, PowerSample, ProcList,
    ProcRow, ProcSnapshot, ProcState, Ratio, RwRate, Sec, Section, ServiceLink, ServiceRow,
    ServiceState, Sig, SignalId, Snapshot, Sum, TcpSample, ThermalSample, Ticks, Timed,
    VolumeSample, Why, WindowSample, unix_seconds,
};

/// One reading.
struct Reading<'a> {
    pc: &'a Pc,
    now: Mono,
    /// There was one before, so that a speed can be given.
    is_second: bool,
}

impl Pc {
    pub(super) fn read(&mut self, now: Mono) -> Snapshot {
        let since = self.last.as_ref().map_or(now, |last| last.at);
        self.use_up((now.0 - since.0) as f64);
        self.seen += 1;
        let first = self.seen <= 2;
        let seconds = (now.0 - Self::BEGINS.0) / 1000;
        let is_due = |every: u64| first || seconds.is_multiple_of(every);
        let sees_windows = is_due(self.periods.windows);
        let lists = is_due(self.sweeps_every());
        let knows_limit = !first && seconds % self.periods.limit == 1 % self.periods.limit;
        self.count(now, is_due);
        if sees_windows {
            for hung in &mut self.hung {
                hung.since.get_or_insert(now);
            }
        }

        let mut next = self.last.take().unwrap_or_else(|| {
            let mut empty = Snapshot::empty(0, now, 0, Why::NotSampledYet);
            empty.caps = Caps {
                disk_counters: Sig::Value(true),
                service: if self.service {
                    ServiceLink::Connected
                } else {
                    ServiceLink::NotInstalled
                },
                closed_events: Vec::new(),
            };
            empty
        });
        let read = Reading {
            pc: self,
            now,
            is_second: self.seen >= 2,
        };
        next.seq += 1;
        next.at = now;
        next.unix_s = unix_seconds(filetime(now)) + self.clock_s;
        let limit = match next.cpu.get() {
            _ if knows_limit => read.timed(read.sig(SignalId::CpuLimit, ratio(self.limit.0))),
            Some(cpu) => cpu.limit,
            None => read.later(),
        };
        next.cpu = Sec::new(now, read.cpu(limit));
        next.mem = read.memory();
        next.disks = Sec::new(now, read.disks());
        next.vols = read.volumes();
        if is_due(self.periods.net) {
            next.nics = Sec::new(now, vec![read.nic()]);
            next.net = Sec::new(now, read.net());
        }
        match self.periods.gpu {
            Some(every) if is_due(every) => next.gpus = Sec::new(now, read.gpus()),
            Some(_) => {}
            None => next.gpus = Sec::missing(now, Why::Paused),
        }
        next.power = Sec::new(now, read.power());
        if knows_limit {
            next.thermal = Sec::new(now, read.thermal());
        }
        if sees_windows {
            next.windows = read.windows();
        }
        if lists {
            (next.procs, next.apps) = read.processes();
        }
        next.services = read.services();
        next.signin = read.sig(SignalId::SessionSignin, filetime(self.signin));
        next.last_start = read.sig(SignalId::SessionLastStart, self.last_start);
        next.restart_pending = read.sig(SignalId::UpdateRestartPending, self.restart_pending);
        let closed = |id: SignalId| self.hidden.iter().copied().find(|(other, _)| *other == id);
        let events = SignalId::EVENTS.iter().copied();
        next.caps.closed_events = events.filter_map(closed).collect();
        let events = self.events.iter().copied();
        next.events = events.filter(|it| closed(it.signal).is_none()).collect();
        if lists {
            self.listed = now;
            for proc in self.apps.iter_mut().flat_map(|app| &mut app.procs) {
                proc.used = [0.; 3];
            }
        }
        self.last = Some(next.clone());
        next
    }

    /// In the notification area the processes are read faster while a rule waits for them.
    fn sweeps_every(&self) -> u64 {
        match self.periods.sweep {
            5 if self.wanted.iter().any(|id| id != SignalId::ProcNet) => 2,
            period => period,
        }
    }

    /// `None`: nobody wants to know this about each process.
    fn counts_every(&self, id: SignalId) -> Option<u64> {
        let (always, asked) = if id == SignalId::ProcGpu {
            (2, 10)
        } else {
            (1, 2)
        };
        if self.periods.counts {
            return Some(always);
        }
        (self.periods.gpu.is_some() && self.wanted.contains(id)).then_some(asked)
    }

    /// What is used now is in the next list, also when that list is read only later.
    fn use_up(&mut self, ms: f64) {
        for proc in self.apps.iter_mut().flat_map(|app| &mut app.procs) {
            let rates = [proc.cpu, proc.thread, proc.io];
            let counted = [proc.disk, proc.net, proc.gpu];
            let sums = proc.used.iter_mut().chain(&mut proc.uses);
            for (sum, rate) in sums.zip(rates.into_iter().chain(counted)) {
                *sum += rate * ms;
            }
        }
    }

    /// The first reading of a counter only begins to count.
    fn count(&mut self, now: Mono, is_due: impl Fn(u64) -> bool) {
        for (which, id) in COUNTED.into_iter().enumerate() {
            let every = self.counts_every(id);
            let before = self.counted[which].filter(|_| every.is_some());
            if before.is_some() && !every.is_some_and(&is_due) {
                continue;
            }
            self.counted[which] = every.map(|_| now);
            for proc in self.apps.iter_mut().flat_map(|app| &mut app.procs) {
                let used = std::mem::take(&mut proc.uses[which]);
                proc.counted[which] = before.map(|before| used / (now.0 - before.0) as f64);
            }
        }
    }
}

impl Reading<'_> {
    fn sig<T>(&self, id: SignalId, value: T) -> Sig<T> {
        match self.pc.hidden.iter().find(|(hidden, _)| *hidden == id) {
            Some((_, why)) => Sig::Unavailable(*why),
            None => Sig::Value(value),
        }
    }

    /// It needs two readings.
    fn rate<T>(&self, id: SignalId, value: T) -> Sig<T> {
        if self.is_second {
            self.sig(id, value)
        } else {
            Sig::Unavailable(Why::NotSampledYet)
        }
    }

    /// One of [`COUNTED`]. Disks and network need the optional service.
    fn counted<T>(&self, id: SignalId, value: Option<T>) -> Sig<T> {
        let missing = match self.pc.periods.gpu {
            _ if id != SignalId::ProcGpu && !self.pc.service => Why::NeedsService,
            None => Why::Paused,
            Some(_) => Why::NotSampledYet,
        };
        let value = value.filter(|_| missing != Why::NeedsService);
        Sig::from_option(value, missing).and_then(|value| self.sig(id, value))
    }

    fn cadence(&self, which: usize) -> Option<Cadence> {
        let (pc, id) = (self.pc, COUNTED[which]);
        let mut procs = pc.apps.iter().flat_map(|app| &app.procs);
        let found = procs.find_map(|proc| self.counted(id, proc.counted[which]).into_value());
        found.and(pc.counted[which]).map(|at| Cadence {
            at,
            period_ms: pc.counts_every(id).unwrap_or(0) as u32 * 1000,
        })
    }

    fn part<T>(&self, data: Sig<T>) -> Sec<T> {
        match data {
            Sig::Value(data) => Sec::new(self.now, data),
            Sig::Unavailable(why) => Sec::missing(self.now, why),
        }
    }

    fn later<T>(&self) -> Timed<T> {
        Timed::missing(self.now, Why::NotSampledYet)
    }

    fn timed<T>(&self, val: Sig<T>) -> Timed<T> {
        Timed { at: self.now, val }
    }

    fn cpu(&self, limit: Timed<Ratio>) -> CpuSample {
        let pc = self.pc;
        let total = pc
            .cpu
            .unwrap_or(pc.load_of_apps() + pc.interrupts.0)
            .min(1.);
        let procs = pc.apps.iter().flat_map(|app| &app.procs);
        let low: f64 = procs.filter(|it| it.priority < 8).map(|it| it.cpu).sum();
        CpuSample {
            total: self.rate(SignalId::CpuTotal, ratio(total)),
            kernel: self.rate(SignalId::CpuTotal, ratio(total / 5.)),
            interrupts: self.rate(SignalId::CpuInterrupts, ratio(pc.interrupts.0)),
            interrupts_lp: self.rate(SignalId::CpuInterrupts, ratio(pc.interrupts.1)),
            per_lp: Sig::Unavailable(Why::NotSampledYet),
            idle_prio: self.timed(self.rate(SignalId::CpuIdlePrio, ratio(low.min(1.)))),
            utility: self.later(),
            mhz: self.later(),
            limit,
            counts: Timed::new(
                self.now,
                tasklumen_core::model::ProcCounts {
                    processes: pc.apps.len() as u32,
                    threads: 900,
                    handles: 60_000,
                },
            ),
            uptime_ms: self.now.0,
        }
    }

    fn memory(&self) -> Sec<MemSample> {
        let pc = self.pc;
        let sample = MemSample {
            total: pc.memory,
            available: pc.free,
            commit: self.sig(SignalId::MemCommit, pc.commit.0),
            commit_limit: self.sig(SignalId::MemCommitLimit, pc.commit.1),
            page_reads: self.rate(SignalId::MemPageReads, pc.page_reads as f32),
            pages: self.rate(SignalId::MemPages, pc.pages as f32),
            composition: self.later(),
            compressed: self.later(),
            paged_pool: Sig::Value(400 * MB),
            nonpaged_pool: Sig::Value(300 * MB),
        };
        let total = self.sig(SignalId::MemTotal, ());
        self.part(total.and_then(|()| self.sig(SignalId::MemAvailable, sample)))
    }

    fn disks(&self) -> Vec<DiskSample> {
        (0..)
            .zip(&self.pc.disks)
            .map(|(number, disk)| self.disk(number, disk))
            .collect()
    }

    fn disk(&self, number: u32, disk: &Disk) -> DiskSample {
        let pc = self.pc;
        let procs = pc.apps.iter().flat_map(|app| &app.procs);
        let moved: f64 = procs.map(|proc| proc.disk).sum();
        let bytes = disk.bytes.unwrap_or(if disk.windows { moved } else { 0. });
        let front = pc.apps.iter().find(|app| Some(app.name) == pc.front);
        let roles = DiskRoles {
            windows: disk.windows,
            pagefile: disk.pagefile,
            focus: front.is_some_and(|app| Some(app.drive) == disk.letter),
        };
        let media = self.sig(SignalId::DiskMedia, disk.media).into_value();
        let fixed = self.sig(SignalId::DiskFixed, disk.fixed).into_value();
        DiskSample {
            id: DiskId {
                number,
                generation: 0,
            },
            at: self.now,
            media: media.unwrap_or(Media::Unknown),
            fixed: fixed.unwrap_or(true),
            roles: self.sig(SignalId::DiskRoles, roles),
            active: self.rate(SignalId::DiskActive, ratio(disk.active)),
            latency: self.rate(SignalId::DiskLatency, disk.latency as f32),
            read: self.rate(SignalId::DiskRead, (bytes * 0.75) as f32),
            write: self.rate(SignalId::DiskWrite, (bytes * 0.25) as f32),
            read_ops: self.rate(SignalId::DiskReadOps, disk.reads as f32),
            write_ops: self.rate(SignalId::DiskWriteOps, disk.writes as f32),
            queue: self.sig(SignalId::DiskQueue, 1),
            temp: self.timed(self.sig(SignalId::DiskTemp, DeciC(410))),
        }
    }

    fn volumes(&self) -> Sec<Vec<VolumeSample>> {
        let of = |(number, disk): (u32, &Disk)| {
            Some(VolumeSample {
                letter: disk.letter?,
                disk: Some(DiskId {
                    number,
                    generation: 0,
                }),
                windows: disk.windows,
                pagefile: disk.pagefile,
                free: self.sig(SignalId::VolFree, disk.free),
                total: self.sig(SignalId::VolTotal, disk.total),
            })
        };
        let volumes = (0..).zip(&self.pc.disks).filter_map(of).collect();
        self.part(self.sig(SignalId::VolMap, volumes))
    }

    fn nic(&self) -> NicSample {
        let net = &self.pc.net;
        NicSample {
            id: NicId(7),
            rx: self.rate(SignalId::NicRx, net.rx as f32),
            tx: self.rate(SignalId::NicTx, net.tx as f32),
            link: self.sig(SignalId::NicLink, net.link),
        }
    }

    fn net(&self) -> NetSample {
        let net = &self.pc.net;
        let tcp = TcpSample {
            sent: net.sent as f32,
            resent: net.resent as f32,
        };
        let sent = self.rate(SignalId::TcpSent, ());
        NetSample {
            default_if: self.sig(SignalId::NicDefault, net.online.then_some(NicId(7))),
            online: self.sig(SignalId::NetOnline, net.online),
            metered: self.sig(SignalId::NetMetered, false),
            tcp: sent.and_then(|()| self.rate(SignalId::TcpResent, tcp)),
        }
    }

    fn gpus(&self) -> Vec<GpuSample> {
        let of = |(id, gpu): (u64, &Gpu)| {
            let memory = |id, value: Option<u64>| {
                let has_some = Sig::from_option(value, Why::NotSupported);
                has_some.and_then(|value| self.sig(id, value))
            };
            GpuSample {
                id: GpuId(id),
                kind: gpu.kind,
                load: self.rate(SignalId::GpuLoad, ratio(gpu.load)),
                engines: Vec::new(),
                dedicated: memory(SignalId::GpuDedicated, gpu.memory.map(|it| it.0)),
                dedicated_total: memory(SignalId::GpuDedicatedTotal, gpu.memory.map(|it| it.1)),
                shared: Sig::Value(200 * MB),
                temp: self.later(),
                fan_rpm: self.later(),
                power: self.later(),
            }
        };
        (1..).zip(&self.pc.gpus).map(of).collect()
    }

    fn power(&self) -> PowerSample {
        PowerSample {
            mode: self.sig(SignalId::PowerMode, self.pc.mode),
            source: self.sig(SignalId::PowerSource, self.pc.power),
        }
    }

    fn thermal(&self) -> ThermalSample {
        ThermalSample {
            limit: self.sig(SignalId::ThermalLimit, ratio(self.pc.limit.0)),
            reason: self.sig(SignalId::ThermalReason, self.pc.limit.1),
            zones: Vec::new(),
        }
    }

    fn windows(&self) -> Sec<WindowSample> {
        let pc = self.pc;
        let app = |name: &str| pc.apps.iter().find(|app| app.name == name);
        let hung = pc.hung.iter().filter_map(|hung| {
            Some(HungWindow {
                id: app(hung.app)?.id,
                group: pc.group(hung.app),
                since: hung.since?,
                debugged: Sig::Value(hung.debugged),
                minimized: hung.minimized,
            })
        });
        let focus = pc.front.and_then(app).map(|app| FocusApp {
            proc: app.id,
            group: pc.group(app.name),
            last_front: pc.behind_since.unwrap_or(self.now),
            in_front: pc.behind_since.is_none(),
        });
        let sample = WindowSample {
            tops: Vec::new(),
            hung: hung.collect(),
            focus: focus.and_then(|it| self.sig(SignalId::WinFocus, it).into_value()),
        };
        self.part(self.sig(SignalId::WinHung, sample))
    }

    fn services(&self) -> Sec<Vec<ServiceRow>> {
        let later = Why::NotSampledYet;
        let of = |(name, host): &(&'static str, &'static str)| {
            let host = self.pc.apps.iter().find(|app| app.name == *host);
            let state = if host.is_some() {
                ServiceState::Running
            } else {
                ServiceState::Stopped
            };
            ServiceRow {
                name: (*name).into(),
                display_name: (*name).into(),
                state,
                proc: host.map(|app| app.id),
                shared: false,
                per_user: false,
                start: Sig::Unavailable(later),
                host_group: Sig::Unavailable(later),
                description: Sig::Unavailable(later),
            }
        };
        let rows = self.pc.services.iter().map(of).collect();
        self.part(self.sig(SignalId::SvcPids, rows))
    }

    fn processes(&self) -> (Sec<ProcSnapshot>, Sec<AppTable>) {
        let pc = self.pc;
        let always_there = [
            SignalId::ProcList,
            SignalId::ProcStarted,
            SignalId::ProcWsPrivate,
            SignalId::ProcCommit,
            SignalId::ProcHandles,
            SignalId::ProcThreads,
        ];
        let missing = always_there.iter().find_map(|id| self.sig(*id, ()).why());
        if let Some(why) = missing {
            return (Sec::missing(self.now, why), Sec::missing(self.now, why));
        }
        let mut rows = Vec::new();
        let mut groups = Vec::new();
        for app in &pc.apps {
            let group = pc.group(app.name);
            let mine: Vec<_> = app.procs.iter().map(|proc| self.row(proc, group)).collect();
            groups.push(table_row(app, group, &mine));
            rows.extend(mine);
        }
        let list = ProcList {
            rows,
            ended: Vec::new(),
            period_ms: pc.sweeps_every() as u32 * 1000,
            missed: Sig::Value(0),
            disk: self.cadence(0),
            net: self.cadence(1),
            gpu: self.cadence(2),
        };
        let apps = AppTable::from(groups);
        (Sec::new(self.now, list.into()), Sec::new(self.now, apps))
    }

    fn row(&self, proc: &Proc, group: GroupId) -> ProcRow {
        let ms = (self.now.0 - self.pc.listed.0) as f64;
        let [cpu, thread, io] = proc.used.map(|sum| if ms > 0. { sum / ms } else { 0. });
        let [disk, net, gpu] = proc.counted;
        let parts = |rate: f64| ((rate * 0.75) as f32, (rate * 0.25) as f32);
        let io = IoRate {
            read: parts(io).0,
            write: parts(io).1,
            other: 0.,
        };
        let disk = disk.map(parts).map(|(read, write)| RwRate { read, write });
        let net = net.map(parts).map(|(rx, tx)| NetRate { rx, tx });
        let gpu = gpu.map(|load| GpuUse {
            load: ratio(load.min(1.)),
            engine: EngineKind::Graphics,
        });
        let later = Why::NotSampledYet;
        ProcRow {
            id: proc.id,
            parent: proc.parent,
            name: proc.file.into(),
            class: proc.class,
            session: proc.session,
            group,
            cpu: self.rate(SignalId::ProcCpu, ratio(cpu.min(1.))),
            cpu_utility: Sig::Unavailable(later),
            cpu_time: Ticks(0),
            cycles: 0,
            max_thread_cpu: self.rate(SignalId::ProcMaxThreadCpu, ratio(thread.min(1.))),
            ws: proc.private,
            ws_private: proc.private,
            ws_peak: proc.private,
            ws_delta: Sig::Unavailable(later),
            commit: proc.commit,
            paged_pool: 0,
            nonpaged_pool: 0,
            faults: 0,
            faults_delta: Sig::Unavailable(later),
            hard_faults: Sig::Unavailable(later),
            priority: proc.priority,
            threads: 12,
            handles: proc.handles,
            io: IoTotals::default(),
            io_rate: self.rate(SignalId::ProcIo, io),
            disk: self.counted(SignalId::ProcDisk, disk),
            net: self.counted(SignalId::ProcNet, net),
            gpu: self.counted(SignalId::ProcGpu, gpu),
            gpu_mem: Sig::Unavailable(later),
            state: if proc.suspended {
                ProcState::Suspended
            } else {
                ProcState::Running
            },
            eco: Sig::Unavailable(later),
            critical: Sig::Value(false),
            job: Sig::Unavailable(later),
            slow: None,
        }
    }
}

fn table_row(app: &App, id: GroupId, rows: &[ProcRow]) -> AppGroup {
    let share = |one: Ratio, other: Ratio| ratio(f64::from(one.get() + other.get()).min(1.));
    let io = rows.iter().map(|row| row.io_rate.map(IoRate::read_write));
    let sum = GroupSum {
        cpu: Sum::of(rows.iter().map(|row| row.cpu), share),
        ws_private: rows.iter().map(|row| row.ws_private).sum(),
        commit: rows.iter().map(|row| row.commit).sum(),
        io: Sum::of(io, |one, other| one + other),
        disk: Sum::of(rows.iter().map(|row| row.disk), |one, other| RwRate {
            read: one.read + other.read,
            write: one.write + other.write,
        }),
        net: Sum::of(rows.iter().map(|row| row.net), |one, other| NetRate {
            rx: one.rx + other.rx,
            tx: one.tx + other.tx,
        }),
        gpu: Sum::of(rows.iter().map(|row| row.gpu), |one, other| GpuUse {
            load: share(one.load, other.load),
            ..one
        }),
        threads: rows.iter().map(|row| row.threads).sum(),
        handles: rows.iter().map(|row| row.handles).sum(),
    };
    AppGroup {
        id,
        key: app.key.clone(),
        kind: app.kind,
        section: if app.kind == AppKind::App {
            Section::App
        } else {
            Section::Windows
        },
        title: app.title.clone(),
        publisher: None,
        closable: Sig::Value(app.closable),
        provisional: app.provisional,
        lead: app.id,
        members: app.procs.iter().map(|proc| proc.id).collect(),
        windows: Vec::new(),
        sum,
    }
}
