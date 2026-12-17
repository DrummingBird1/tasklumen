//! One list after the other, with processes that come, go and take over numbers.

use super::*;
use crate::model::{
    IoTotals, Timetable,
    raw::{RawCpu, RawExtra, RawExtraProc, RawLp, RawTransfer},
};

/// One second, and one millisecond, in the unit of [`Ticks`].
const SECOND: u64 = 10_000_000;
const MS: u64 = 10_000;

/// The calendar clock when Windows started.
const BOOT: u64 = 1_000 * SECOND;

/// A process that has done nothing yet.
pub(in crate::derive) fn raw_proc(id: ProcId) -> RawProc {
    RawProc {
        id,
        parent_pid: 0,
        name: format!("{}.exe", id.pid).into(),
        class: ProcClass::Program,
        session: 1,
        base_priority: 8,
        threads: 1,
        handles: 10,
        cycles: 0,
        user: Ticks(0),
        kernel: Ticks(0),
        busiest_thread: None,
        suspended: false,
        ws: 0,
        ws_private: 0,
        ws_peak: 0,
        commit: 0,
        paged_pool: 0,
        nonpaged_pool: 0,
        faults: 0,
        hard_faults: 0,
        io: IoTotals::default(),
        disk: Sig::Value(RawTransfer::default()),
        job: Sig::Value(0),
    }
}

/// Its row after the first list.
pub(crate) fn row(id: ProcId) -> ProcRow {
    let proc = raw_proc(id);
    let name = proc.name.clone();
    super::row(
        &proc,
        name,
        None,
        Counters::of(&proc),
        None,
        Sig::Unavailable(NOT_YET),
    )
}

/// A program of the user about which everything is known, and nothing is special.
pub(crate) fn identity(path: Option<&str>) -> Identity {
    Identity {
        path: path.map(Into::into),
        package: Sig::Value(None),
        app_id: Sig::Value(None),
        same_user: Sig::Value(true),
        elevated: Sig::Value(false),
        critical: Sig::Value(false),
        core: false,
        company: None,
        description: None,
    }
}

/// A process that started this many milliseconds after Windows and has worked this long.
fn worker(pid: u32, start: u64, worked: u64) -> RawProc {
    let id = ProcId {
        pid,
        start: BOOT + start * MS,
    };
    RawProc {
        user: Ticks(worked * MS),
        ..raw_proc(id)
    }
}

struct Story {
    processes: Processes,
    table: Timetable,
}

impl Story {
    fn new() -> Self {
        let mut table = Timetable::idle(Mono(0));
        for row in [Row::Sweep, Row::Service, Row::Columns] {
            table.set(Mono(0), row, Pace::Every(Duration::from_secs(1)));
        }
        Self {
            processes: Processes::new(),
            table,
        }
    }

    fn take(&mut self, now: u64, raw: RawTick) -> Arc<ProcSnapshot> {
        let moment = Moment {
            now: Mono(now),
            filetime: BOOT + now * MS,
            table: &self.table,
        };
        if let Some(mut draft) = self.processes.take(&raw, moment) {
            let performance = Sig::Value(1.5);
            let group_of = |id: ProcId| Some(GroupId(id.pid));
            self.processes
                .complete(&mut draft, moment, performance, |id| id.pid == 99, group_of);
            self.processes.publish(draft);
        }
        self.processes.section(moment).data.into_value().unwrap()
    }

    /// A list that was read at this time. The PC has two processors, and nobody asks how busy they
    /// are.
    fn list(&mut self, now: u64, rows: Vec<RawProc>) -> Arc<ProcSnapshot> {
        let cpu = RawCpu {
            per_lp: vec![RawLp::default(); 2],
        };
        let raw = RawTick {
            cpu: reading(now, cpu),
            ..procs(now, rows)
        };
        self.take(now, raw)
    }
}

fn reading<T>(at: u64, data: T) -> crate::model::raw::New<T> {
    Some(Reading {
        at: Mono(at),
        data: Ok(data),
    })
}

fn procs(now: u64, rows: Vec<RawProc>) -> RawTick {
    let list = RawProcs {
        rows,
        ..Default::default()
    };
    RawTick {
        procs: reading(now, Arc::new(list)),
        ..Default::default()
    }
}

/// Percent of all processors with three digits, by the number of the process.
fn cpu(list: &ProcSnapshot, pid: u32) -> Sig<f32> {
    let percent = find(list, pid).cpu.map(Ratio::percent);
    percent.map(|percent| (percent * 1000.).round() / 1000.)
}

fn find(list: &ProcSnapshot, pid: u32) -> &ProcRow {
    list.rows.iter().find(|row| row.id.pid == pid).unwrap()
}

const MISSING: Sig<f32> = Sig::Unavailable(NOT_YET);

#[test]
fn a_process_that_has_just_started_has_a_load_at_once() {
    let mut story = Story::new();
    let first = story.list(5000, vec![worker(8, 1000, 700)]);
    assert_eq!(cpu(&first, 8), MISSING);
    let rows = vec![
        worker(8, 1000, 700),
        worker(12, 5400, 500),
        // It was there before, but nobody knows what it did then.
        worker(16, 2000, 900),
    ];
    let second = story.list(6000, rows);
    assert_eq!(cpu(&second, 8), Sig::Value(0.));
    assert_eq!(cpu(&second, 12), Sig::Value(25.));
    assert_eq!(cpu(&second, 16), MISSING);
    // A change of size means nothing without a size before.
    assert_eq!(find(&second, 12).ws_delta, Sig::Unavailable(NOT_YET));
    assert_eq!(find(&second, 12).faults_delta, Sig::Unavailable(NOT_YET));
}

#[test]
fn a_number_that_comes_back_belongs_to_somebody_new() {
    let mut story = Story::new();
    story.list(5000, vec![worker(8, 1000, 900)]);
    let after = story.list(6000, vec![worker(8, 5500, 100)]);
    assert_eq!(cpu(&after, 8), Sig::Value(5.));
    assert_eq!(after.ended, [worker(8, 1000, 0).id]);
}

#[test]
fn a_late_list_gives_the_same_load_as_two_in_time() {
    for times in [
        vec![5000, 6000, 7000],
        vec![5000, 7000],
        vec![5000, 5400, 7000],
    ] {
        let mut story = Story::new();
        for now in times {
            // 30 % of two processors.
            let busy = worker(8, 0, now * 6 / 10);
            let io = IoTotals {
                read: now * 4,
                ..Default::default()
            };
            let last = story.list(now, vec![RawProc { io, ..busy }]);
            if now == 7000 {
                assert_eq!(cpu(&last, 8), Sig::Value(30.));
                let rate = find(&last, 8).io_rate.into_value().unwrap();
                assert_eq!((rate.read, rate.write), (4000., 0.));
            }
        }
    }
}

#[test]
fn a_list_that_failed_is_left_out_of_the_comparison() {
    let mut story = Story::new();
    story.list(5000, vec![worker(8, 0, 0)]);
    let failed = RawTick {
        procs: Some(Reading {
            at: Mono(6000),
            data: Err(Why::SourceFailed),
        }),
        ..Default::default()
    };
    let moment = Moment {
        now: Mono(6000),
        filetime: BOOT + 6000 * MS,
        table: &Story::new().table,
    };
    assert!(story.processes.take(&failed, moment).is_none());
    let section = story.processes.section(moment);
    assert_eq!(
        (section.at, section.data.why()),
        (Mono(6000), Some(Why::SourceFailed))
    );
    // Nobody could count them. That does not mean that there are none.
    let counts = story.processes.counts(moment, Mono(0));
    assert_eq!(counts.val, Sig::Unavailable(Why::SourceFailed));
    let after = story.list(7000, vec![worker(8, 0, 1000)]);
    assert_eq!(cpu(&after, 8), Sig::Value(25.));
}

#[test]
fn sleep_is_neither_a_huge_load_nor_a_tiny_one() {
    let mut story = Story::new();
    story.list(5000, vec![worker(8, 1000, 0)]);
    story.processes.slept();
    let night = 5000 + 8 * 3_600_000;
    let rows = vec![worker(8, 1000, 900), worker(12, night - 300, 200)];
    let after = story.list(night, rows);
    assert_eq!([cpu(&after, 8), cpu(&after, 12)], [MISSING; 2]);
    assert_eq!(find(&after, 12).io_rate, Sig::Unavailable(NOT_YET));
    let rows = vec![worker(8, 1000, 1900), worker(12, night - 300, 200)];
    let next = story.list(night + 1000, rows);
    assert_eq!(
        [cpu(&next, 8), cpu(&next, 12)],
        [Sig::Value(50.), Sig::Value(0.)]
    );
}

#[test]
fn a_counter_that_goes_back_takes_only_its_own_value_away() {
    let mut story = Story::new();
    let with = |worked, hard_faults, ws| RawProc {
        hard_faults,
        ws,
        ..worker(8, 1000, worked)
    };
    story.list(5000, vec![with(700, u32::MAX, 500)]);
    let after = story.list(6000, vec![with(900, 3, 200)]);
    let row = find(&after, 8);
    assert_eq!(cpu(&after, 8), Sig::Value(10.));
    assert_eq!(row.hard_faults, MISSING);
    assert_eq!(row.ws_delta, Sig::Value(-300));
    let after = story.list(7000, vec![with(100, 5, 200)]);
    assert_eq!(cpu(&after, 8), MISSING);
    assert_eq!(find(&after, 8).hard_faults, Sig::Value(2.));
}

#[test]
fn programs_that_nobody_saw_are_counted() {
    let mut story = Story::new();
    let mut list = |now: u64, last_number, rows| {
        let mut raw = procs(now, rows);
        let Some(Reading { data: Ok(list), .. }) = &mut raw.procs else {
            unreachable!()
        };
        Arc::make_mut(list).last_number = last_number;
        story.take(now, raw).missed
    };
    let old = || vec![worker(8, 0, 0), worker(12, 0, 0)];
    assert_eq!(list(5000, Some(50), old()), Sig::Unavailable(NOT_YET));
    let mut more = old();
    more.push(worker(16, 5500, 0));
    // Four started, and only one of them is still there.
    assert_eq!(list(6000, Some(54), more), Sig::Value(3));
    // The one with the highest number has ended.
    assert_eq!(list(7000, Some(51), old()), Sig::Value(0));
    assert_eq!(list(8000, Some(55), old()), Sig::Value(1));
    assert_eq!(list(9000, None, old()), Sig::Unavailable(Why::NotSupported));
}

#[test]
fn the_last_start_is_that_of_the_first_session_of_a_user() {
    let of_windows = |pid, start| RawProc {
        session: 0,
        ..worker(pid, start, 0)
    };
    let mut story = Story::new();
    // Session 0 goes on over a "fast startup"; the others are new since 3,600,000 ms.
    let first = vec![
        of_windows(8, 100),
        worker(16, 3_600_500, 0),
        worker(12, 3_600_000, 0),
    ];
    story.list(3_700_000, first);
    assert_eq!(story.processes.last_start(), Sig::Value(Mono(3_600_000)));
    // It is decided once. Otherwise signing in again would look like a start of Windows.
    story.list(
        3_701_000,
        vec![of_windows(8, 100), worker(20, 3_700_500, 0)],
    );
    assert_eq!(story.processes.last_start(), Sig::Value(Mono(3_600_000)));

    let mut alone = Story::new();
    alone.list(5000, vec![of_windows(8, 100)]);
    assert_eq!(alone.processes.last_start(), Sig::Value(Mono(0)));

    // The clock was set back after this one had started.
    let mut wrong = Story::new();
    wrong.list(5000, vec![worker(8, 9000, 0)]);
    assert_eq!(
        wrong.processes.last_start(),
        Sig::Unavailable(Why::SourceFailed)
    );
}

#[test]
fn what_gives_way_to_everything_else_is_added_up() {
    let mut story = Story::new();
    let idle = |pid, priority, worked| RawProc {
        base_priority: priority,
        ws: 700,
        class: if pid == 16 {
            ProcClass::MemoryCompression
        } else {
            ProcClass::Program
        },
        ..worker(pid, 0, worked)
    };
    let rows = |worked| vec![idle(8, 4, worked), idle(12, 6, worked), idle(16, 8, worked)];
    story.list(5000, rows(0));
    story.list(6000, rows(200));
    let moment = Moment {
        now: Mono(6000),
        filetime: 0,
        table: &story.table,
    };
    let processes = &story.processes;
    let idle_prio = processes.idle_prio(moment, Mono(0)).val;
    assert_eq!(idle_prio.map(Ratio::percent), Sig::Value(20.));
    let compressed = processes.compressed(moment, Mono(0));
    assert_eq!(compressed, Timed::new(Mono(6000), 700));
    let expected = ProcCounts {
        processes: 3,
        threads: 3,
        handles: 30,
    };
    let counts = processes.counts(moment, Mono(0));
    assert_eq!(counts, Timed::new(Mono(6000), expected));
}

#[test]
fn a_thread_that_never_stops_fills_one_processor() {
    let second = Some(Duration::from_secs(1));
    let busy = |ms: u64, wall| busiest_thread(Some(Ticks(ms * MS)), wall).map(Ratio::percent);
    assert_eq!(busy(500, second), Sig::Value(50.));
    // Two steps of the clock fell into this second that belong to the time around it.
    assert_eq!(busy(1015, second), Sig::Value(100.));
    assert_eq!(busy(1200, second), Sig::Unavailable(Why::SourceFailed));
    assert_eq!(busy(100, Some(Duration::from_millis(150))), MISSING);
    assert_eq!(busy(100, None), MISSING);
    assert_eq!(busiest_thread(None, second), Sig::Unavailable(NOT_YET));
}

#[test]
fn disk_counters_that_are_wrong_or_empty_are_never_shown() {
    let transfer = |read| {
        Sig::Value(RawTransfer {
            read,
            write: read / 2,
        })
    };
    let rows = |read| {
        let disk = transfer(read);
        vec![
            RawProc {
                disk,
                ..worker(8, 0, 0)
            },
            worker(12, 0, 0),
        ]
    };
    // What the test of the counters said, and how much the process has read in the second.
    let shown = |test: Option<Result<bool, Why>>, read: u64| {
        let mut story = Story::new();
        let raw = RawTick {
            disk_counters: test.map(|data| Reading {
                at: Mono(4000),
                data,
            }),
            ..procs(5000, rows(0))
        };
        story.take(5000, raw);
        let list = story.list(6000, rows(read));
        assert_eq!(list.disk.is_some(), test == Some(Ok(true)) && read > 0);
        find(&list, 8).disk.map(|rate| (rate.read, rate.write))
    };
    let needs_service = Sig::Unavailable(Why::NeedsService);
    assert_eq!(shown(Some(Ok(true)), 800), Sig::Value((800., 400.)));
    assert_eq!(shown(Some(Ok(false)), 800), needs_service);
    assert_eq!(shown(None, 800), Sig::Unavailable(NOT_YET));
    assert_eq!(
        shown(Some(Err(Why::SourceFailed)), 800),
        Sig::Unavailable(Why::SourceFailed)
    );
    // This version of Windows leaves the counters of all processes at 0.
    assert_eq!(shown(Some(Ok(true)), 0), needs_service);
}

#[test]
fn the_service_counts_what_windows_does_not() {
    let mut story = Story::new();
    let id = worker(8, 0, 0).id;
    for (now, bytes) in [(5000, 100), (6000, 350)] {
        let counted = RawExtraProc {
            id,
            net_rx: Some(bytes),
            net_tx: Some(0),
            disk_read: Some(bytes * 2),
            disk_write: Some(0),
        };
        let extra = RawExtra {
            procs: vec![counted],
            lost_events: 0,
        };
        let raw = RawTick {
            disk_counters: reading(now, false),
            extra: reading(now, extra),
            service: Some(ServiceLink::Connected),
            ..procs(now, vec![worker(8, 0, 0)])
        };
        let list = story.take(now, raw);
        if now == 6000 {
            let row = find(&list, 8);
            assert_eq!(row.net, Sig::Value(NetRate { rx: 250., tx: 0. }));
            assert_eq!(row.disk, Sig::Value(rw_rate([500., 0.])));
            let read = Cadence {
                at: Mono(6000),
                period_ms: 1000,
            };
            assert_eq!([list.net, list.disk], [Some(read); 2]);
        }
    }
}

#[test]
fn states_and_the_saving_of_power_come_from_several_sources() {
    let mut story = Story::new();
    let columns = |throttled| {
        Arc::new(ProcSlow {
            throttled,
            ..ProcSlow::missing(Mono(5000), Why::AccessDenied)
        })
    };
    let rows = vec![
        RawProc {
            suspended: true,
            ..worker(99, 0, 0)
        },
        RawProc {
            base_priority: 4,
            ..worker(8, 0, 0)
        },
        worker(12, 0, 0),
        worker(16, 0, 0),
        worker(20, 0, 0),
    ];
    let of = |pid| worker(pid, 0, 0).id;
    let raw = RawTick {
        columns: vec![
            (of(8), columns(Sig::Value(true))),
            (of(12), columns(Sig::Value(true))),
            (of(16), columns(Sig::Value(false))),
            (of(20), columns(Sig::Unavailable(Why::AccessDenied))),
        ],
        ..procs(5000, rows.clone())
    };
    let list = story.take(5000, raw);
    assert_eq!(find(&list, 99).state, ProcState::Suspended);
    assert_eq!(find(&list, 99).eco, Sig::Unavailable(NOT_YET));
    let eco = [8, 12, 16, 20].map(|pid| find(&list, pid).eco);
    let denied = Sig::Unavailable(Why::AccessDenied);
    let expected = [Eco::EfficiencyMode, Eco::Throttled, Eco::Off].map(Sig::Value);
    assert_eq!((&eco[..3], eco[3]), (&expected[..], denied));
    // Nobody has read the columns for more than three periods.
    let mut awake = rows;
    awake[0].suspended = false;
    let list = story.take(8001, procs(8001, awake));
    assert_eq!(find(&list, 99).state, ProcState::NotResponding);
    assert_eq!(find(&list, 8).eco, Sig::Unavailable(Why::SourceFailed));
    assert!(find(&list, 8).slow.is_some());
}

#[test]
fn the_columns_go_when_nobody_looks_at_them_any_more() {
    let mut story = Story::new();
    let id = worker(8, 0, 0).id;
    let raw = RawTick {
        columns: vec![(
            id,
            Arc::new(ProcSlow::missing(Mono(5000), Why::AccessDenied)),
        )],
        ..procs(5000, vec![worker(8, 0, 0)])
    };
    story.take(5000, raw);
    story.table.set(Mono(5000), Row::Columns, Pace::Idle);
    let list = story.list(15_000, vec![worker(8, 0, 0)]);
    assert!(find(&list, 8).slow.is_some());
    let list = story.list(15_001, vec![worker(8, 0, 0)]);
    assert!(find(&list, 8).slow.is_none());
}

#[test]
fn an_identity_can_come_before_its_process_and_goes_with_it() {
    let mut story = Story::new();
    let young = worker(12, 5200, 0);
    let raw = RawTick {
        identities: vec![(young.id, Arc::new(identity(None)))],
        ..procs(5000, vec![worker(8, 0, 0)])
    };
    let list = story.take(5000, raw);
    // Unknown is not "no".
    assert_eq!(find(&list, 8).critical, Sig::Unavailable(NOT_YET));
    let list = story.list(6000, vec![worker(8, 0, 0), young]);
    assert_eq!(find(&list, 12).critical, Sig::Value(false));
    assert_eq!(story.processes.identities().len(), 1);
    story.list(7000, vec![worker(8, 0, 0)]);
    assert!(story.processes.identities().is_empty());
}
