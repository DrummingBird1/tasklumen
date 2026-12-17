//! A PC made by hand. Each value says how it is right now, and a test changes only what it is about.
//!
//! It knows nothing of the rules. [`super::reading`] turns the values into snapshots.

use std::ops::{Deref, DerefMut};
use tasklumen_core::model::{
    AppKey, AppKind, GpuKind, GroupId, LinkSpeed, Media, Mono, PowerMode, PowerSource, ProcClass,
    ProcId, Ratio, SignalId, SignalSet, Snapshot, SysEvent, Title, Why, unix_seconds,
};

pub(super) const MB: u64 = 1 << 20;
pub(super) const GB: u64 = 1 << 30;

#[derive(Clone, Debug)]
pub(super) struct Pc {
    pub memory: u64,
    pub free: u64,
    /// What is promised to programs, and how much can be.
    pub commit: (u64, u64),
    /// Per second, between memory and disk.
    pub pages: f64,
    pub page_reads: f64,
    /// The whole processor. `None`: what the apps take together.
    pub cpu: Option<f64>,
    /// Interrupts: of the whole processor, and of the logical one with the most.
    pub interrupts: (f64, f64),
    pub disks: Vec<Disk>,
    pub net: Net,
    pub gpus: Vec<Gpu>,
    /// How fast the processor may be, and the reason as Windows gives it.
    pub limit: (f64, u32),
    pub mode: PowerMode,
    pub power: PowerSource,
    pub apps: Vec<App>,
    /// The service, and the app in whose process it runs.
    pub services: Vec<(&'static str, &'static str)>,
    pub hung: Vec<Hung>,
    /// The app that the user works with.
    pub front: Option<&'static str>,
    /// When Tasklumen itself came in front of it.
    pub behind_since: Option<Mono>,
    pub signin: Mono,
    pub last_start: Mono,
    /// How far somebody has moved the clock on the wall, in seconds.
    pub clock_s: i64,
    pub restart_pending: bool,
    pub events: Vec<SysEvent>,
    /// The optional service of Tasklumen. It counts disks and network for each process.
    pub service: bool,
    /// What cannot be read, and why.
    pub hidden: Vec<(SignalId, Why)>,
    pub periods: Periods,
    /// What the rules want to know sooner.
    pub wanted: SignalSet,
    /// Readings since the start, or since the PC woke up.
    pub seen: u64,
    pub last: Option<Snapshot>,
    /// When the processes were read last, and when each of [`COUNTED`] was.
    pub listed: Mono,
    pub counted: [Option<Mono>; 3],
}

/// What a process does with the disks, the network and a graphics card has a rhythm of its own.
pub(super) const COUNTED: [SignalId; 3] =
    [SignalId::ProcDisk, SignalId::ProcNet, SignalId::ProcGpu];

/// Seconds from one reading to the next.
#[derive(Clone, Copy, Debug)]
pub(super) struct Periods {
    pub fast: u64,
    pub sweep: u64,
    pub windows: u64,
    pub limit: u64,
    pub net: u64,
    /// `None`: never, to save power.
    pub gpu: Option<u64>,
    /// [`COUNTED`] is read all the time, and not only while a rule asks for it.
    pub counts: bool,
}

impl Periods {
    /// A page is open.
    pub(super) const PAGE: Self = Self {
        fast: 1,
        sweep: 1,
        windows: 2,
        limit: 5,
        net: 1,
        gpu: Some(1),
        counts: true,
    };

    /// Only the icon in the notification area is there.
    pub(super) const TRAY: Self = Self {
        fast: 1,
        sweep: 5,
        windows: 5,
        limit: 10,
        net: 10,
        gpu: Some(10),
        counts: false,
    };

    /// The same while Windows saves power. Nobody can ask for more then.
    pub(super) const SAVER: Self = Self {
        fast: 2,
        sweep: 10,
        windows: 10,
        limit: 10,
        net: 10,
        gpu: None,
        counts: false,
    };
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Disk {
    pub letter: Option<char>,
    pub media: Media,
    pub fixed: bool,
    pub windows: bool,
    pub pagefile: bool,
    pub active: f64,
    pub latency: f64,
    /// Bytes per second. `None`: what the apps move together, if this is the disk with Windows.
    pub bytes: Option<f64>,
    pub reads: f64,
    pub writes: f64,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Net {
    /// Bits per second.
    pub link: LinkSpeed,
    /// Bytes per second.
    pub rx: f64,
    pub tx: f64,
    pub online: bool,
    /// Segments per second.
    pub sent: f64,
    pub resent: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Gpu {
    pub kind: GpuKind,
    pub load: f64,
    /// Its own memory: what is used, and how much it has.
    pub memory: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Hung {
    pub app: &'static str,
    /// `None`: nobody has seen it yet.
    pub since: Option<Mono>,
    pub debugged: bool,
    pub minimized: bool,
}

/// An app, or a part of Windows.
#[derive(Clone, Debug)]
pub(super) struct App {
    pub name: &'static str,
    pub title: Title,
    pub kind: AppKind,
    pub key: AppKey,
    pub closable: bool,
    /// Nobody knows yet which app it really is.
    pub provisional: bool,
    /// Where its program lies.
    pub drive: char,
    /// The first one gives the app its name. The fields of it can be used on the app.
    pub procs: Vec<Proc>,
}

#[derive(Clone, Debug)]
pub(super) struct Proc {
    pub id: ProcId,
    pub parent: Option<ProcId>,
    pub file: &'static str,
    pub class: ProcClass,
    pub session: u32,
    pub priority: i8,
    /// Of the whole processor.
    pub cpu: f64,
    /// Its busiest thread, of one logical processor.
    pub thread: f64,
    /// Bytes per second: what it asks for, what reaches the disks, and the network.
    pub io: f64,
    pub disk: f64,
    pub net: f64,
    pub gpu: f64,
    /// Memory that only it uses, and what it was promised.
    pub private: u64,
    pub commit: u64,
    pub handles: u32,
    pub suspended: bool,
    /// Processor, thread and bytes since the last list: each rate times the milliseconds.
    pub used: [f64; 3],
    /// The same for [`COUNTED`], and what the last reading of it said.
    pub uses: [f64; 3],
    pub counted: [Option<f64>; 3],
}

impl Deref for App {
    type Target = Proc;

    fn deref(&self) -> &Proc {
        &self.procs[0]
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Proc {
        &mut self.procs[0]
    }
}

pub(super) fn ratio(share: f64) -> Ratio {
    Ratio::try_from(share as f32).unwrap()
}

/// The clock of [`ProcId::start`].
pub(super) fn filetime(at: Mono) -> u64 {
    const WINDOWS_STARTED: u64 = 133_900_000_000_000_000;
    WINDOWS_STARTED + at.0 * 10_000
}

impl Pc {
    /// When a story begins: an hour after Windows started.
    pub(super) const BEGINS: Mono = Mono(3_600_000);

    /// 8 GB, one SSD, graphics without memory of their own, and nothing to do.
    pub(super) fn laptop() -> Self {
        let mut pc = Self {
            memory: 0,
            free: 0,
            commit: (0, 0),
            pages: 20.,
            page_reads: 2.,
            cpu: None,
            interrupts: (0.004, 0.02),
            disks: vec![Disk::ssd('C')],
            net: Net {
                link: LinkSpeed {
                    rx: 400_000_000,
                    tx: 400_000_000,
                },
                rx: 20_000.,
                tx: 4_000.,
                online: true,
                sent: 40.,
                resent: 0.,
            },
            gpus: vec![Gpu {
                kind: GpuKind::Gpu,
                load: 0.04,
                memory: None,
            }],
            limit: (1., 0),
            mode: PowerMode::Balanced,
            power: PowerSource {
                on_ac: true,
                battery: Some(tasklumen_core::model::Sig::Value(ratio(0.8))),
            },
            apps: Vec::new(),
            services: vec![
                ("DcomLaunch", "DCOM"),
                ("wuauserv", "Windows Update"),
                ("UsoSvc", "Update Orchestrator"),
                ("WinDefend", "Windows Security"),
            ],
            hung: Vec::new(),
            front: Some("Quillbrook Writer"),
            behind_since: None,
            signin: Mono(60_000),
            last_start: Mono(0),
            clock_s: 0,
            restart_pending: false,
            events: Vec::new(),
            service: true,
            hidden: Vec::new(),
            periods: Periods::PAGE,
            wanted: SignalSet::EMPTY,
            seen: 0,
            last: None,
            listed: Self::BEGINS,
            counted: [None; 3],
        };
        let system = pc.part("System", "System", Title::Name("System".into()));
        system.class = ProcClass::System;
        system.id = ProcId { pid: 4, start: 0 };
        system.cpu = 0.005;
        for (file, name, private) in [
            ("svchost.exe", "DCOM", 20),
            ("svchost.exe", "Windows Update", 30),
            ("svchost.exe", "Update Orchestrator", 12),
            ("MsMpEng.exe", "Windows Security", 180),
            ("explorer.exe", "Windows Explorer", 120),
        ] {
            let part = pc.part(name, file, Title::ServiceHost(name.into()));
            part.private = private * MB;
            part.commit = 2 * private * MB;
            part.cpu = 0.002;
        }
        for (name, private) in [
            ("Northwind Browser", 700),
            ("Quillbrook Writer", 300),
            ("Fernwhistle Chat", 250),
        ] {
            let app = pc.app(name);
            app.private = private * MB;
            app.commit = 2 * private * MB;
            app.cpu = 0.008;
        }
        pc.with_memory(8)
    }

    /// 32 GB, a fast disk and a hard disk, a graphics card, and no battery.
    pub(super) fn desktop() -> Self {
        let mut pc = Self::laptop().with_memory(32);
        pc.disks.push(Disk {
            windows: false,
            pagefile: false,
            ..Disk::hard_disk('D')
        });
        pc.gpus = vec![Gpu {
            kind: GpuKind::Gpu,
            load: 0.04,
            memory: Some((GB, 8 * GB)),
        }];
        pc.power.battery = None;
        pc
    }

    /// Just under half of it is free.
    pub(super) fn with_memory(mut self, gb: u64) -> Self {
        self.memory = gb * GB;
        self.free = gb * GB * 45 / 100;
        self.commit = (gb * GB * 7 / 10, gb * GB * 3 / 2);
        self
    }

    pub(super) fn with(mut self, periods: Periods) -> Self {
        self.periods = periods;
        self
    }

    pub(super) fn without_service(mut self) -> Self {
        self.service = false;
        self
    }

    /// The app with this name. If it does not run yet, it starts now.
    pub(super) fn app(&mut self, name: &'static str) -> &mut App {
        let key = AppKey::of_program(Some("Contoso"), &format!("{name}.exe"));
        self.named(name, key, AppKind::App, Title::Name(name.into()))
    }

    /// The same for a part of Windows.
    pub(super) fn part(
        &mut self,
        name: &'static str,
        file: &'static str,
        title: Title,
    ) -> &mut App {
        let kind = match title {
            Title::ServiceHost(_) | Title::SharedHost(_) => AppKind::Service,
            _ => AppKind::Windows,
        };
        let part = self.named(name, AppKey::of_service(name, false), kind, title);
        part.file = file;
        part.session = 0;
        part.closable = false;
        part
    }

    fn named(&mut self, name: &'static str, key: AppKey, kind: AppKind, title: Title) -> &mut App {
        let place = self.apps.iter().position(|app| app.name == name);
        let place = place.unwrap_or_else(|| {
            let first = self.new_proc();
            self.apps.push(App {
                name,
                title,
                kind,
                key,
                closable: true,
                provisional: false,
                drive: 'C',
                procs: vec![first],
            });
            self.apps.len() - 1
        });
        &mut self.apps[place]
    }

    /// One more process of this app, which starts now.
    pub(super) fn helper(&mut self, name: &'static str) -> &mut Proc {
        let helper = self.new_proc();
        let app = self.app(name);
        app.procs.push(helper);
        app.procs.last_mut().unwrap()
    }

    /// What was there before the story has run for a minute, or since the user signed in.
    fn new_proc(&self) -> Proc {
        let procs = self.apps.iter().flat_map(|app| &app.procs);
        let pid = procs.map(|proc| proc.id.pid).fold(996, u32::max) + 4;
        let start = match &self.last {
            Some(last) => last.at,
            None => Mono((Self::BEGINS.0 - 60_000).max(self.signin.0 + 1000)),
        };
        Proc {
            id: ProcId {
                pid,
                start: filetime(start),
            },
            parent: None,
            file: "app.exe",
            class: ProcClass::Program,
            session: 1,
            priority: 8,
            cpu: 0.,
            thread: 0.,
            io: 0.,
            disk: 0.,
            net: 0.,
            gpu: 0.,
            private: 40 * MB,
            commit: 60 * MB,
            handles: 300,
            suspended: false,
            used: [0.; 3],
            uses: [0.; 3],
            counted: [None; 3],
        }
    }

    /// What installs the updates. A service of Windows starts it.
    pub(super) fn update_worker(&mut self) -> &mut App {
        let starter = self.part("DCOM", "svchost.exe", Title::ServiceHost("DCOM".into()));
        let starter = starter.id;
        let title = Title::Name("Windows Modules Installer Worker".into());
        let worker = self.part("TiWorker", "TiWorker.exe", title);
        worker.parent = Some(starter);
        worker
    }

    pub(super) fn group(&self, name: &str) -> GroupId {
        let place = self.apps.iter().position(|app| app.name == name);
        GroupId(place.map_or(u32::MAX, |place| place as u32 + 1))
    }

    /// Its window does not answer. Somebody sees it in the next reading of the windows.
    pub(super) fn hangs(&mut self, app: &'static str) -> &mut Hung {
        self.hung.push(Hung {
            app,
            since: None,
            debugged: false,
            minimized: false,
        });
        self.hung.last_mut().unwrap()
    }

    /// Windows writes it into its log, so many seconds before the newest reading.
    pub(super) fn report(&mut self, signal: SignalId, event_id: u16, link: u128, seconds_ago: u64) {
        let at = Mono(self.now().0.saturating_sub(seconds_ago * 1000));
        self.events.push(SysEvent {
            signal,
            event_id,
            at,
            unix_s: unix_seconds(filetime(at)),
            link: Some(link),
        });
        self.events.sort_by_key(|event| event.at);
    }

    pub(super) fn hide(&mut self, signal: SignalId, why: Why) {
        self.hidden.push((signal, why));
    }

    pub(super) fn now(&self) -> Mono {
        self.last.as_ref().map_or(Self::BEGINS, |last| last.at)
    }

    pub(super) fn load_of_apps(&self) -> f64 {
        let procs = self.apps.iter().flat_map(|app| &app.procs);
        procs.map(|proc| proc.cpu).sum()
    }

    /// This app works so much that the whole processor is at `load`.
    pub(super) fn works(&mut self, app: &'static str, load: f64) {
        self.app(app).cpu = 0.;
        let others = self.load_of_apps() + self.interrupts.0;
        self.app(app).cpu = (load - others).max(0.);
    }

    /// Nothing happens for so many seconds, and the first reading after that has no speeds again.
    pub(super) fn sleep(&mut self, seconds: u64) -> Mono {
        let wakes = Mono(self.now().0 + seconds * 1000);
        if let Some(last) = &mut self.last {
            last.at = wakes;
        }
        self.listed = wakes;
        self.counted = [None; 3];
        self.seen = 0;
        wakes
    }
}

impl Disk {
    pub(super) fn ssd(letter: char) -> Self {
        Self {
            letter: Some(letter),
            media: Media::Ssd,
            fixed: true,
            windows: true,
            pagefile: true,
            active: 0.02,
            latency: 0.4,
            bytes: None,
            reads: 20.,
            writes: 20.,
            free: 200 * GB,
            total: 476 * GB,
        }
    }

    pub(super) fn hard_disk(letter: char) -> Self {
        Self {
            media: Media::Hdd,
            latency: 6.,
            free: 700 * GB,
            total: 1863 * GB,
            ..Self::ssd(letter)
        }
    }

    /// Busy all the time, with this many milliseconds for each request.
    pub(super) fn is_busy(&mut self, latency: f64) {
        self.active = 1.;
        self.latency = latency;
    }
}
