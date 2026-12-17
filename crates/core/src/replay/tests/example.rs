//! A snapshot with something private in every place where something private can be.

use crate::{
    model::*,
    rules::{
        ActionId, Arg, ArgName, Args, Bar, BarName, Basis, Confidence, Device, Evidence, Finding,
        HeadId, Picture, Proof, ReasonId, RuleId, Slot, Standing, Subject, VariantId, Verdict,
        VerdictState,
    },
};
use std::sync::Arc;

/// What must not be in a recording: a name that is in every private text, a title in the language of
/// Windows, addresses, and the beginnings or all of the numbers that only this PC has.
pub(super) const PRIVATE: &[&str] = &[
    "melville",
    "the launcher",
    "192.0.2.7",
    "198.51.100.9",
    "48612",
    "134344",
    "17900",
    "1689399632855040",
    "65432109",
    "465452",
    "88010203040506070809",
];

/// When Windows started, in September 2026, on both calendars.
const CALENDAR: i64 = 1_790_000_000;
const START: u64 = 134_344_736_001_234_567;
pub(super) const AT: Mono = Mono(90_000_000);
const NIC: NicId = NicId(1_689_399_632_855_040);
const GPU: GpuId = GpuId(65_432_109);

/// The app of the person.
pub(super) const PHOTO: ProcId = started(48_612, 4000);
const HELPER: ProcId = started(48_700, 4001);
pub(super) const NOTES: ProcId = started(5_120, 3000);
/// A service of somebody else than Windows.
const UPDATER: ProcId = started(3_300, 20);
pub(super) const LAUNCHER: ProcId = started(900, 5);
pub(super) const WORKER: ProcId = started(5_600, 5000);
const SYSTEM: ProcId = ProcId { pid: 4, start: 0 };

/// So many seconds after the start of Windows.
pub(super) const fn started(pid: u32, after_s: u64) -> ProcId {
    ProcId {
        pid,
        start: START + after_s * 10_000_000,
    }
}

pub(super) fn text(text: &str) -> Arc<str> {
    text.into()
}

fn share(part: f32) -> Ratio {
    Ratio::try_from(part).unwrap()
}

/// All fields are written down, so that a new one leads here. If it can hold a text, put something
/// private into it.
pub(super) fn row(id: ProcId, parent: Option<ProcId>, name: &str, group: u32) -> ProcRow {
    ProcRow {
        id,
        parent,
        name: text(name),
        class: ProcClass::Program,
        session: 1,
        group: GroupId(group),
        cpu: Sig::Value(share(0.01)),
        cpu_utility: Sig::Value(0.015),
        cpu_time: Ticks(123_000),
        cycles: 456_000,
        max_thread_cpu: Sig::Value(share(0.1)),
        ws: 90 << 20,
        ws_private: 60 << 20,
        ws_peak: 120 << 20,
        ws_delta: Sig::Value(-4096),
        commit: 80 << 20,
        paged_pool: 300_000,
        nonpaged_pool: 20_000,
        faults: 5000,
        faults_delta: Sig::Value(9),
        hard_faults: Sig::Value(0.5),
        priority: 8,
        threads: 12,
        handles: 340,
        io: IoTotals::default(),
        io_rate: Sig::Value(IoRate {
            read: 1000.,
            write: 500.,
            other: 20.,
        }),
        disk: Sig::Value(RwRate {
            read: 800.,
            write: 0.,
        }),
        net: Sig::Value(NetRate { rx: 60., tx: 9. }),
        gpu: Sig::Value(GpuUse {
            load: share(0.1),
            engine: EngineKind::Graphics,
        }),
        gpu_mem: Sig::Value(GpuMem {
            dedicated: 70 << 20,
            shared: 2 << 20,
        }),
        state: ProcState::Running,
        eco: Sig::Value(Eco::Off),
        critical: Sig::Value(false),
        job: Sig::Value(0),
        slow: Some(Arc::new(ProcSlow {
            path: Sig::Value(text(r"C:\Users\Melville\photo.exe")),
            command_line: Sig::Value(text("photo.exe --password=melville")),
            description: Sig::Value(text("Melville Photo")),
            publisher: Sig::Value(text("Melville Ltd")),
            user: Sig::Value(text(r"OFFICE\Melville")),
            ..ProcSlow::missing(AT, Why::AccessDenied)
        })),
    }
}

pub(super) fn app(id: u32, key: AppKey, title: Title, members: &[ProcId]) -> AppGroup {
    fn sum<T>(value: Sig<T>) -> Sum<T> {
        Sum {
            value,
            partial: false,
        }
    }
    AppGroup {
        id: GroupId(id),
        key,
        kind: AppKind::App,
        section: Section::App,
        title,
        publisher: Some(text("Melville Ltd")),
        closable: Sig::Value(true),
        provisional: false,
        lead: members[0],
        members: members.to_vec(),
        windows: vec![text("Letter to Melville.txt")],
        sum: GroupSum {
            cpu: sum(Sig::Value(share(0.02))),
            ws_private: 120 << 20,
            commit: 160 << 20,
            io: sum(Sig::Value(3000.)),
            disk: sum(Sig::Value(RwRate {
                read: 1600.,
                write: 0.,
            })),
            net: sum(Sig::Value(NetRate { rx: 120., tx: 18. })),
            gpu: sum(Sig::Unavailable(Why::NotSampledYet)),
            threads: 24,
            handles: 680,
        },
    }
}

pub(super) fn photo_key() -> AppKey {
    AppKey::of_program(Some("Melville Ltd"), "Melville.exe")
}

pub(super) fn photo_title() -> Title {
    Title::Name(text("Melville Photo"))
}

pub(super) fn procs(rows: Vec<ProcRow>) -> Sec<ProcSnapshot> {
    let each_second = Some(Cadence {
        at: AT,
        period_ms: 1000,
    });
    let list = ProcList {
        rows,
        ended: vec![started(48_612, 1)],
        period_ms: 1000,
        missed: Sig::Value(1),
        disk: each_second,
        net: each_second,
        gpu: each_second,
    };
    Sec::new(AT, list.into())
}

fn cpu() -> CpuSample {
    CpuSample {
        total: Sig::Value(share(0.3125)),
        kernel: Sig::Value(share(0.0625)),
        interrupts: Sig::Value(share(0.01)),
        interrupts_lp: Sig::Value(share(0.02)),
        per_lp: Sig::Value([0.5, 0.25, 0.375, 0.125].map(share).to_vec()),
        idle_prio: Timed::new(AT, Ratio::ZERO),
        utility: Timed::new(AT, 0.4),
        mhz: Timed::new(
            AT,
            Mhz {
                value: 2900.,
                nominal: false,
            },
        ),
        limit: Timed::new(AT, Ratio::FULL),
        counts: Timed::new(
            AT,
            crate::model::ProcCounts {
                processes: 7,
                threads: 84,
                handles: 2380,
            },
        ),
        uptime_ms: AT.0,
    }
}

fn memory() -> MemSample {
    MemSample {
        total: 8 << 30,
        available: 300 << 20,
        commit: Sig::Value(11 << 30),
        commit_limit: Sig::Value(13 << 30),
        page_reads: Sig::Value(210.),
        pages: Sig::Value(800.),
        composition: Timed::new(
            AT,
            MemParts {
                standby: 290 << 20,
                modified: 80 << 20,
                free: 10 << 20,
            },
        ),
        compressed: Timed::new(AT, 600 << 20),
        paged_pool: Sig::Value(400 << 20),
        nonpaged_pool: Sig::Value(300 << 20),
    }
}

const DISK: DiskId = DiskId {
    number: 0,
    generation: 1,
};

fn disk() -> DiskSample {
    DiskSample {
        id: DISK,
        at: AT,
        media: Media::Ssd,
        fixed: true,
        roles: Sig::Value(DiskRoles {
            windows: true,
            pagefile: true,
            focus: false,
        }),
        active: Sig::Value(share(0.375)),
        latency: Sig::Value(0.0012),
        read: Sig::Value(3.5e6),
        write: Sig::Value(1.25e6),
        read_ops: Sig::Value(210.),
        write_ops: Sig::Value(35.),
        queue: Sig::Value(1),
        temp: Timed::new(AT, DeciC(415)),
    }
}

fn volume() -> VolumeSample {
    VolumeSample {
        letter: 'C',
        disk: Some(DISK),
        windows: true,
        pagefile: true,
        free: Sig::Value(60 << 30),
        total: Sig::Value(474 << 30),
    }
}

fn graphics() -> GpuSample {
    GpuSample {
        id: GPU,
        kind: GpuKind::Gpu,
        load: Sig::Value(share(0.25)),
        engines: vec![EngineLoad {
            kind: EngineKind::Graphics,
            load: Sig::Value(share(0.25)),
        }],
        dedicated: Sig::Value(1 << 30),
        dedicated_total: Sig::Value(4 << 30),
        shared: Sig::Value(90 << 20),
        temp: Timed::new(AT, DeciC(520)),
        fan_rpm: Timed::missing(AT, Why::NotSupported),
        power: Timed::new(AT, share(0.2)),
    }
}

fn service(name: &str, state: ServiceState, proc: Option<ProcId>) -> ServiceRow {
    ServiceRow {
        name: text(name),
        display_name: text("The name in the language of Melville"),
        state,
        proc,
        shared: true,
        per_user: false,
        start: Sig::Value(ServiceStart::Manual),
        host_group: Sig::Value(text("melvillesvcs")),
        description: Sig::Value(text("Updates the programs of Melville")),
    }
}

fn verdict() -> Verdict {
    let subject: Subject =
        serde_json::from_value(serde_json::json!({"group": 5, "level": "Named"})).unwrap();
    let named = || {
        let app = Arg::App {
            group: GroupId(5),
            key: photo_key(),
            title: photo_title(),
        };
        (ArgName::App, app)
    };
    let low = Finding {
        rule: RuleId::R01,
        variant: VariantId::MemLowNamed,
        args: Args::from([
            (ArgName::Free, Arg::Bytes(300 << 20)),
            (ArgName::Total, Arg::Bytes(8 << 30)),
            named(),
            (ArgName::Size, Arg::Bytes(3 << 30)),
        ]),
        subject: Some(subject),
        evidence: [
            Evidence::Limit {
                signal: SignalId::MemAvailable,
                value: Arg::Bytes(300 << 20),
                limit: Arg::Bytes(512 << 20),
                held_s: 20,
            },
            Evidence::App {
                group: GroupId(7),
                title: Title::Name(text("Melville Notes")),
                value: Arg::Bytes(1 << 30),
            },
            Evidence::Process {
                id: HELPER,
                name: text("melville-helper.exe"),
            },
        ]
        .into_iter()
        .collect(),
        score: 61.2,
        confidence: Confidence::High,
        slot: Slot::Headline,
        action: Some(ActionId::OpenPage(PageRef {
            page: Page::Details,
            sort: Some(Column::Cpu),
            select: Some(RowRef::Process(PHOTO)),
        })),
        since: AT,
    };
    let hung = Finding {
        rule: RuleId::R12,
        variant: VariantId::HungNamed,
        args: Args::from([named()]),
        slot: Slot::Also,
        ..low.clone()
    };
    Verdict {
        state: VerdictState::Finding,
        headline: Some(low),
        also: [hung].into_iter().collect(),
        basis: Some(Basis::Measured { s: 20, of: None }),
        proof: Some(Proof {
            reason: ReasonId::MemLimit,
            args: Args::from([(ArgName::Limit, Arg::Bytes(512 << 20))]),
            second: Some(ActionId::OpenPage(PageRef {
                page: Page::Performance(PerfView::Nic(NIC)),
                sort: None,
                select: None,
            })),
            picture: Picture::Apps {
                by: Column::Memory,
                bars: vec![
                    Bar {
                        groups: [GroupId(5)].into_iter().collect(),
                        name: BarName::App(photo_title()),
                        value: Arg::Bytes(3 << 30),
                        lit: true,
                    },
                    Bar {
                        groups: [GroupId(4)].into_iter().collect(),
                        name: BarName::WindowsUpdate,
                        value: Arg::Bytes(2 << 30),
                        lit: false,
                    },
                ],
                others: Some(Arg::Bytes(1 << 30)),
                no_app: None,
                free: Some(Arg::Bytes(300 << 20)),
            },
        }),
        devices: vec![
            Device {
                view: PerfView::Memory,
                standing: Some(Standing::Over),
                head: HeadId::MemoryLow,
                args: Args::from([
                    (ArgName::Free, Arg::Bytes(300 << 20)),
                    (ArgName::Total, Arg::Bytes(8 << 30)),
                ]),
            },
            Device {
                view: PerfView::Gpu(GPU),
                standing: Some(Standing::Normal),
                head: HeadId::GraphicsNormal,
                args: Args::from([(ArgName::Pct, Arg::Share(share(0.25)))]),
            },
        ],
        ..Verdict::checking()
    }
}

/// Windows has been running for 25 hours, and memory is low.
pub(super) fn snapshot() -> Snapshot {
    let name = |name: &str| Title::Name(text(name));
    let host = |name: &str| Title::ServiceHost(text(name));
    let svc = |name| AppKey::of_service(name, false);
    let exe = |file| AppKey::of_program(None, file);
    Snapshot {
        seq: 700,
        at: AT,
        unix_s: CALENDAR + 90_000,
        cpu: Sec::new(AT, cpu()),
        mem: Sec::new(AT, memory()),
        disks: Sec::new(AT, vec![disk()]),
        vols: Sec::new(AT, vec![volume()]),
        nics: Sec::new(
            AT,
            vec![NicSample {
                id: NIC,
                rx: Sig::Value(1000.),
                tx: Sig::Value(200.),
                link: Sig::Value(LinkSpeed {
                    rx: 100_000_000,
                    tx: 100_000_000,
                }),
            }],
        ),
        net: Sec::new(
            AT,
            NetSample {
                default_if: Sig::Value(Some(NIC)),
                online: Sig::Value(true),
                metered: Sig::Value(false),
                tcp: Sig::Value(TcpSample {
                    sent: 25.,
                    resent: 0.5,
                }),
            },
        ),
        gpus: Sec::new(AT, vec![graphics()]),
        power: Sec::new(
            AT,
            PowerSample {
                mode: Sig::Value(PowerMode::Balanced),
                source: Sig::Value(PowerSource {
                    on_ac: true,
                    battery: Some(Sig::Value(share(0.75))),
                }),
            },
        ),
        thermal: Sec::new(
            AT,
            ThermalSample {
                limit: Sig::Value(Ratio::FULL),
                reason: Sig::Value(0),
                zones: vec![ThermalZone {
                    name: text("Melville board 3"),
                    temp: Sig::Value(DeciC(415)),
                }],
            },
        ),
        procs: procs(vec![
            row(SYSTEM, None, "System", 1),
            row(LAUNCHER, None, "svchost.exe", 2),
            row(UPDATER, None, "melville-updater.exe", 6),
            row(WORKER, Some(LAUNCHER), "TiWorker.exe", 4),
            row(PHOTO, None, "Melville.exe", 5),
            row(HELPER, Some(PHOTO), "melville-helper.exe", 5),
            row(NOTES, None, "notes-by-melville.exe", 7),
        ]),
        apps: Sec::new(
            AT,
            vec![
                app(1, exe("System"), name("System"), &[SYSTEM]),
                app(2, svc("DcomLaunch"), host("The launcher"), &[LAUNCHER]),
                app(4, exe("TiWorker.exe"), name("The installer"), &[WORKER]),
                app(5, photo_key(), photo_title(), &[PHOTO, HELPER]),
                app(6, svc("MelvilleSvc"), host("Melville Updates"), &[UPDATER]),
                app(
                    7,
                    AppKey::of_package("Melville.Notes_8wekyb3d8bbwe"),
                    name("Melville Notes"),
                    &[NOTES],
                ),
            ]
            .into(),
        ),
        sessions: Sec::new(
            AT,
            vec![SessionRow {
                id: 1,
                state: SessionState::Active,
                own: true,
                user: Sig::Value(text("Melville")),
                signin: Sig::Value(started(0, 60).start),
                idle: Sig::Unavailable(Why::AccessDenied),
                client: Sig::Value(text("LAPTOP-OF-MELVILLE")),
            }],
        ),
        signin: Sig::Value(started(0, 60).start),
        last_start: Sig::Value(Mono(80_000_000)),
        services: Sec::new(
            AT,
            vec![
                service("DcomLaunch", ServiceState::Running, Some(LAUNCHER)),
                service("MelvilleSvc", ServiceState::Running, Some(UPDATER)),
                service("MelvilleBackup", ServiceState::Stopped, None),
                service("TrustedInstaller", ServiceState::Stopped, None),
            ],
        ),
        windows: Sec::new(
            AT,
            WindowSample {
                tops: vec![TopWindow {
                    hwnd: 465_452,
                    id: PHOTO,
                    title: text("Melville on the beach.jpg"),
                    flags: WindowFlags::default(),
                }],
                hung: vec![HungWindow {
                    id: PHOTO,
                    group: GroupId(5),
                    since: Mono(89_990_000),
                    debugged: Sig::Value(false),
                    minimized: false,
                }],
                focus: Some(FocusApp {
                    proc: PHOTO,
                    group: GroupId(5),
                    last_front: AT,
                    in_front: true,
                }),
            },
        ),
        ports: Some(Sec::new(
            AT,
            vec![PortRow {
                proto: Proto::Tcp,
                local: "192.0.2.7:50123".parse().unwrap(),
                remote: Some("198.51.100.9:443".parse().unwrap()),
                state: Some(TcpState::Established),
                pid: PHOTO.pid,
                owner: Some(PHOTO),
                services: vec![text("MelvilleSvc")],
            }],
        )),
        restart_pending: Sig::Value(false),
        events: vec![SysEvent {
            signal: SignalId::EvUpdate,
            event_id: 43,
            at: Mono(89_400_000),
            unix_s: CALENDAR + 89_400,
            link: Some(88_010_203_040_506_070_809),
        }],
        caps: Caps {
            disk_counters: Sig::Value(true),
            service: ServiceLink::NotInstalled,
            closed_events: vec![(SignalId::EvDefender, Why::AccessDenied)],
        },
        self_cost: SelfCost {
            collectors: vec![CollectorCost {
                collector: Collector::GpuSensors,
                device: Some(GPU.0),
                cost_ms: Sig::Value(2.5),
                stretched: 1,
                state: CollectorState::Working,
                error: None,
            }],
        },
        verdict: Some(Arc::new(verdict())),
    }
}
