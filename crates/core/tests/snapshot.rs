//! One snapshot with a value in every place.

use std::{sync::Arc, time::Duration};
use tasklumen_core::{
    model::*,
    naming::{Role, RowName},
    replay::Recorder,
    rules::{
        ActionId, Arg, ArgName, Args, Bar, BarName, Basis, Confidence, Device, Evidence, Finding,
        Frame, HeadId, Picture, Proof, ReasonId, RuleId, Slot, Standing, Subject, VariantId,
        Verdict, VerdictState,
    },
};

const AT: Mono = Mono(1_000_000);

fn half() -> Ratio {
    Ratio::try_from(0.5).unwrap()
}

fn text(text: &str) -> Arc<str> {
    text.into()
}

fn app_id() -> ProcId {
    ProcId {
        pid: 4711,
        start: 134_000_000_000_000_000,
    }
}

fn key() -> AppKey {
    AppKey::of_program(Some("Contoso"), "app.exe")
}

fn slow_columns() -> ProcSlow {
    ProcSlow {
        path: Sig::Value(text(r"C:\Program Files\App\app.exe")),
        command_line: Sig::Value(text("app.exe --\u{5d0}\n\"quoted\"")),
        arch: Sig::Value(Arch::Arm64Ec),
        dpi: Sig::Value(DpiAwareness::PerMonitorV2),
        os_context: Sig::Value(OsContext::Ten),
        uac_virtualization: Sig::Value(UacVirtualization::NotAllowed),
        ..ProcSlow::missing(AT, Why::AccessDenied)
    }
}

fn processes() -> ProcSnapshot {
    let row = ProcRow {
        id: app_id(),
        parent: None,
        name: text("app.exe"),
        class: ProcClass::Program,
        session: 1,
        group: GroupId(7),
        cpu: Sig::Value(half()),
        cpu_utility: Sig::Value(1.2),
        cpu_time: Ticks(123),
        cycles: u64::MAX,
        max_thread_cpu: Sig::Value(Ratio::FULL),
        ws: 1,
        ws_private: 2,
        ws_peak: 3,
        ws_delta: Sig::Value(-4),
        commit: 5,
        paged_pool: 6,
        nonpaged_pool: 7,
        faults: 8,
        faults_delta: Sig::Value(9),
        hard_faults: Sig::Value(0.1),
        priority: 8,
        threads: 10,
        handles: 11,
        io: IoTotals {
            read: 12,
            ..Default::default()
        },
        io_rate: Sig::Value(IoRate {
            read: 1.,
            write: 2.,
            other: 3.,
        }),
        disk: Sig::Value(RwRate {
            read: 1.,
            write: 2.,
        }),
        net: Sig::Value(NetRate { rx: 1., tx: 2. }),
        gpu: Sig::Value(GpuUse {
            load: half(),
            engine: EngineKind::VideoDecode,
        }),
        gpu_mem: Sig::Value(GpuMem {
            dedicated: 1,
            shared: 2,
        }),
        state: ProcState::Running,
        eco: Sig::Value(Eco::Throttled),
        critical: Sig::Unavailable(Why::AccessDenied),
        job: Sig::Value(0),
        slow: Some(Arc::new(slow_columns())),
    };
    let reading = Some(Cadence {
        at: AT,
        period_ms: 1000,
    });
    ProcList {
        rows: vec![row],
        ended: vec![ProcId { pid: 8, start: 9 }],
        period_ms: 1000,
        missed: Sig::Value(1),
        disk: reading,
        net: reading,
        gpu: reading,
    }
    .into()
}

fn apps() -> AppTable {
    let full = |value| Sum {
        value: Sig::Value(value),
        partial: false,
    };
    vec![AppGroup {
        id: GroupId(7),
        key: key(),
        kind: AppKind::App,
        section: Section::App,
        title: Title::Name(text("App")),
        publisher: Some(text("Contoso")),
        closable: Sig::Value(true),
        provisional: false,
        lead: app_id(),
        members: vec![app_id()],
        windows: vec![text("Untitled")],
        sum: GroupSum {
            cpu: Sum {
                value: Sig::Value(half()),
                partial: true,
            },
            ws_private: 2,
            commit: 5,
            io: full(3.),
            disk: Sum {
                value: Sig::Unavailable(Why::NeedsService),
                partial: false,
            },
            net: Sum {
                value: Sig::Value(NetRate { rx: 1., tx: 2. }),
                partial: false,
            },
            gpu: Sum {
                value: Sig::Value(GpuUse {
                    load: half(),
                    engine: EngineKind::Graphics,
                }),
                partial: false,
            },
            threads: 10,
            handles: 11,
        },
    }]
    .into()
}

fn bar(name: BarName, lit: bool) -> Bar {
    Bar {
        groups: [GroupId(7)].into_iter().collect(),
        name,
        value: Arg::Share(half()),
        lit,
    }
}

fn verdict() -> Verdict {
    let subject: Subject =
        serde_json::from_value(serde_json::json!({"group": 7, "level": "Named"})).unwrap();
    Verdict {
        state: VerdictState::Finding,
        headline: Some(Finding {
            rule: RuleId::R02,
            variant: VariantId::CpuForeground,
            args: Args::from([
                (
                    ArgName::App,
                    Arg::App {
                        group: GroupId(7),
                        key: key(),
                        title: Title::Name(text("App")),
                    },
                ),
                (ArgName::Share, Arg::Share(half())),
            ]),
            subject: Some(subject),
            evidence: [Evidence::Limit {
                signal: SignalId::CpuTotal,
                value: Arg::Share(Ratio::FULL),
                limit: Arg::Share(half()),
                held_s: 15,
            }]
            .into_iter()
            .collect(),
            score: 45.6,
            confidence: Confidence::High,
            slot: Slot::Headline,
            action: Some(ActionId::OpenPage(PageRef {
                page: Page::Processes,
                sort: Some(Column::Cpu),
                select: Some(RowRef::App(GroupId(7))),
            })),
            since: AT,
        }),
        basis: Some(Basis::Measured { s: 15, of: None }),
        proof: Some(Proof {
            reason: ReasonId::CpuForeground,
            args: Args::default(),
            second: Some(ActionId::AboutService),
            picture: Picture::Apps {
                by: Column::Cpu,
                bars: vec![
                    bar(BarName::App(Title::Name(text("App"))), true),
                    bar(BarName::WindowsUpdate, false),
                ],
                others: Some(Arg::Share(Ratio::ZERO)),
                no_app: None,
                free: None,
            },
        }),
        devices: vec![Device {
            view: PerfView::Nic(NicId(u64::MAX)),
            standing: Some(Standing::Busy),
            head: HeadId::Network,
            args: Args::from([
                (ArgName::Down, Arg::Bits(1.5e9)),
                (ArgName::Up, Arg::Bits(0.)),
            ]),
        }],
        ..Verdict::checking()
    }
}

fn full_snapshot() -> Snapshot {
    let disk = DiskId {
        number: 0,
        generation: 1,
    };
    Snapshot {
        cpu: Sec::new(
            AT,
            CpuSample {
                total: Sig::Value(half()),
                kernel: Sig::Value(Ratio::ZERO),
                interrupts: Sig::Value(Ratio::ZERO),
                interrupts_lp: Sig::Value(Ratio::ZERO),
                per_lp: Sig::Value(vec![half(), half()]),
                idle_prio: Timed::new(AT, Ratio::ZERO),
                utility: Timed::new(AT, 1.5),
                mhz: Timed::new(
                    AT,
                    Mhz {
                        value: 4100.5,
                        nominal: false,
                    },
                ),
                limit: Timed::new(AT, Ratio::FULL),
                counts: Timed::new(
                    AT,
                    ProcCounts {
                        processes: 200,
                        threads: 3000,
                        handles: 90_000,
                    },
                ),
                uptime_ms: 1_000_000,
            },
        ),
        mem: Sec::new(
            AT,
            MemSample {
                total: 16 << 30,
                available: 8 << 30,
                commit: Sig::Value(1),
                commit_limit: Sig::Value(2),
                page_reads: Sig::Value(0.),
                pages: Sig::Value(0.),
                composition: Timed::new(
                    AT,
                    MemParts {
                        standby: 1,
                        modified: 2,
                        free: 3,
                    },
                ),
                compressed: Timed::new(AT, 4),
                paged_pool: Sig::Value(5),
                nonpaged_pool: Sig::Value(6),
            },
        ),
        disks: Sec::new(
            AT,
            vec![DiskSample {
                id: disk,
                at: AT,
                media: Media::Ssd,
                fixed: true,
                roles: Sig::Value(DiskRoles {
                    windows: true,
                    ..Default::default()
                }),
                active: Sig::Value(half()),
                latency: Sig::Value(0.1),
                read: Sig::Value(1.),
                write: Sig::Value(2.),
                read_ops: Sig::Value(3.),
                write_ops: Sig::Value(4.),
                queue: Sig::Value(5),
                temp: Timed::new(AT, DeciC(415)),
            }],
        ),
        vols: Sec::new(
            AT,
            vec![VolumeSample {
                letter: 'C',
                disk: Some(disk),
                windows: true,
                pagefile: true,
                free: Sig::Value(1),
                total: Sig::Value(2),
            }],
        ),
        nics: Sec::new(
            AT,
            vec![NicSample {
                id: NicId(u64::MAX),
                rx: Sig::Value(1.),
                tx: Sig::Value(2.),
                link: Sig::Value(LinkSpeed {
                    rx: 1_000_000_000,
                    tx: 1_000_000_000,
                }),
            }],
        ),
        net: Sec::new(
            AT,
            NetSample {
                default_if: Sig::Value(None),
                online: Sig::Value(true),
                metered: Sig::Value(false),
                tcp: Sig::Value(TcpSample {
                    sent: 1.,
                    resent: 0.,
                }),
            },
        ),
        gpus: Sec::new(
            AT,
            vec![GpuSample {
                id: GpuId(1),
                kind: GpuKind::Gpu,
                load: Sig::Value(half()),
                engines: vec![EngineLoad {
                    kind: EngineKind::Graphics,
                    load: Sig::Value(half()),
                }],
                dedicated: Sig::Value(1),
                dedicated_total: Sig::Value(2),
                shared: Sig::Value(3),
                temp: Timed::new(AT, DeciC(600)),
                fan_rpm: Timed::new(AT, 0),
                power: Timed::new(AT, half()),
            }],
        ),
        power: Sec::new(
            AT,
            PowerSample {
                mode: Sig::Value(PowerMode::Balanced),
                source: Sig::Value(PowerSource {
                    on_ac: true,
                    battery: None,
                }),
            },
        ),
        thermal: Sec::new(
            AT,
            ThermalSample {
                limit: Sig::Value(Ratio::FULL),
                reason: Sig::Value(ThermalSample::HEAT),
                zones: vec![ThermalZone {
                    name: text("CPU"),
                    temp: Sig::Value(DeciC(-5)),
                }],
            },
        ),
        procs: Sec::new(AT, processes()),
        apps: Sec::new(AT, apps()),
        sessions: Sec::new(
            AT,
            vec![SessionRow {
                id: 1,
                state: SessionState::Active,
                own: true,
                user: Sig::Value(text("User")),
                signin: Sig::Value(1),
                idle: Sig::Value(Duration::from_millis(1500)),
                client: Sig::Unavailable(Why::NotSupported),
            }],
        ),
        signin: Sig::Value(1),
        last_start: Sig::Value(AT),
        services: Sec::new(
            AT,
            vec![ServiceRow {
                name: text("wuauserv"),
                display_name: text("Windows Update"),
                state: ServiceState::Running,
                proc: Some(app_id()),
                shared: true,
                per_user: false,
                start: Sig::Value(ServiceStart::AutomaticDelayed),
                host_group: Sig::Value(text("netsvcs")),
                description: Sig::Value(text("Installs updates")),
            }],
        ),
        windows: Sec::new(
            AT,
            WindowSample {
                tops: vec![TopWindow {
                    hwnd: -2,
                    id: app_id(),
                    title: text("Untitled"),
                    flags: WindowFlags::default(),
                }],
                hung: vec![HungWindow {
                    id: app_id(),
                    group: GroupId(7),
                    since: AT,
                    debugged: Sig::Value(false),
                    minimized: false,
                }],
                focus: Some(FocusApp {
                    proc: app_id(),
                    group: GroupId(7),
                    last_front: AT,
                    in_front: true,
                }),
            },
        ),
        ports: Some(Sec::new(
            AT,
            vec![PortRow {
                proto: Proto::Tcp,
                local: "[::1]:80".parse().unwrap(),
                remote: Some("127.0.0.1:5000".parse().unwrap()),
                state: Some(TcpState::Established),
                pid: 4711,
                owner: Some(app_id()),
                services: vec![text("wuauserv")],
            }],
        )),
        restart_pending: Sig::Value(false),
        events: vec![SysEvent {
            signal: SignalId::EvUpdate,
            event_id: 43,
            at: AT,
            unix_s: 1_800_000_000,
            link: Some(u128::MAX),
        }],
        caps: Caps {
            disk_counters: Sig::Value(true),
            service: ServiceLink::Connected,
            closed_events: Vec::new(),
        },
        self_cost: SelfCost {
            collectors: vec![CollectorCost {
                collector: Collector::Disks,
                device: Some(1),
                cost_ms: Sig::Value(2.5),
                stretched: 1,
                state: CollectorState::Retrying(2),
                error: Some(0x8007_0015),
            }],
        },
        verdict: Some(Arc::new(verdict())),
        ..Snapshot::empty(9, AT, 1_800_000_000, Why::NotSampledYet)
    }
}

#[test]
fn it_survives_one_line_of_json() {
    let snapshot = full_snapshot();
    let line = snapshot.to_line().unwrap();
    assert!(!line.contains('\n'));
    let back: Snapshot = serde_json::from_str(&line).unwrap();
    assert_eq!(back, snapshot);
    // Processes and apps can still be found by their number.
    let row = back.procs.get().unwrap().get(app_id()).unwrap();
    assert_eq!(&*row.name, "app.exe");
    let app = back.apps.get().unwrap().group(row.group).unwrap();
    assert_eq!(app.lead, row.id);
}

#[test]
fn every_signal_is_found_in_it() {
    let snapshot = full_snapshot();
    let frame = Frame::from(&snapshot);
    for id in SignalId::ALL {
        assert_eq!(frame.signal(*id), Sig::Value(()), "{id}");
    }
    assert!(frame.procs.is_some());
}

#[test]
fn the_sentence_has_all_its_values() {
    let verdict = verdict();
    assert!(verdict.args().fit(verdict.variant()));
    assert!(verdict.proof.unwrap().fits());
    assert!(verdict.devices.iter().all(Device::fits));
}

#[test]
fn every_picture_survives_json() {
    for picture in [
        Picture::None,
        Picture::Series {
            signal: SignalId::DiskLatency,
            step_s: 1,
            values: vec![Some(0.5), None, Some(31.5)],
            now: Arg::Latency(31.5),
            limit: Some(Arg::Latency(10.)),
        },
        Picture::Pair {
            now: Arg::Bytes(1),
            good: Arg::Bytes(2),
        },
        Picture::Full {
            now: Arg::Bytes(1),
            total: Arg::Bytes(2),
        },
    ] {
        let json = serde_json::to_string(&picture).unwrap();
        assert_eq!(serde_json::from_str::<Picture>(&json).unwrap(), picture);
    }
}

#[test]
fn no_command_line_gets_into_a_recording() {
    const MARKER: &str = "marker-4711";
    let mut snapshot = full_snapshot();
    let mut slow = slow_columns();
    slow.command_line = Sig::Value(text(&format!("app.exe --password={MARKER}")));
    let mut list = ProcList::from(processes());
    list.rows[0].slow = Some(Arc::new(slow));
    snapshot.procs = Sec::new(AT, list.into());
    assert!(snapshot.to_line().unwrap().contains(MARKER));

    let recorded = Recorder::default().anonymous(&snapshot);
    assert!(!recorded.to_line().unwrap().contains(MARKER));
    let mut rows = recorded
        .procs
        .get()
        .into_iter()
        .flat_map(|procs| &procs.rows);
    assert!(rows.all(|row| row.slow.is_none()));
}

#[test]
fn a_row_inside_an_app_has_the_best_name_that_there_is() {
    let mut now = full_snapshot();
    let name = |now: &Snapshot| RowName::of(now, app_id()).unwrap();
    let title = text("Untitled");
    assert_eq!(name(&now), RowName::Window { title, more: 0 });

    now.windows = Sec::missing(AT, Why::NotSampledYet);
    assert_eq!(name(&now), RowName::Services(vec![text("Windows Update")]));

    now.services = Sec::new(AT, Vec::new());
    assert_eq!(name(&now), RowName::Program(text("app.exe")));

    let with = |slow| {
        let mut list = ProcList::from(processes());
        list.rows[0].slow = Some(Arc::new(slow));
        Sec::new(AT, ProcSnapshot::from(list))
    };
    let mut slow = slow_columns();
    slow.description = Sig::Value(text("An app"));
    now.procs = with(slow.clone());
    assert_eq!(name(&now), RowName::Program(text("An app")));

    slow.command_line = Sig::Value(text("app.exe --type=gpu-process"));
    now.procs = with(slow);
    assert_eq!(name(&now), RowName::Role(Role::Graphics));

    let stranger = ProcId { pid: 1, start: 1 };
    assert_eq!(RowName::of(&now, stranger), None);
}

#[test]
fn the_process_that_started_the_others_is_the_main_one() {
    let child = |pid| ProcId { pid, start: 5 };
    // The first process has a window, and the second one started a third.
    let name = |change: fn(&mut ProcRow), id| {
        let mut list = ProcList::from(processes());
        let mut second = list.rows[0].clone();
        second.id = child(2);
        second.parent = Some(app_id());
        change(&mut second);
        let mut third = second.clone();
        third.id = child(3);
        third.parent = Some(child(2));
        list.rows.extend([second, third]);
        let mut now = full_snapshot();
        now.procs = Sec::new(AT, list.into());
        RowName::of(&now, id).unwrap()
    };
    let main = RowName::Role(Role::Main);
    assert_eq!(name(|_| {}, app_id()), main);
    assert_ne!(name(|_| {}, child(2)), main);
    assert_ne!(name(|_| {}, child(3)), main);
    // Processes of another app or of another program do not count.
    assert_ne!(name(|row| row.group = GroupId(8), app_id()), main);
    assert_ne!(name(|row| row.name = text("other.exe"), app_id()), main);
    assert_eq!(name(|row| row.name = text("other.exe"), child(2)), main);
    // Its parent has ended.
    assert_eq!(name(|row| row.parent = None, child(2)), main);
}
