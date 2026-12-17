use super::*;
use crate::{
    device,
    facts::facts,
    options::StartInfo,
    rounds::{Turn, tests::fake},
    shared::tests::{process, shared_and_clock, wait_for},
    win::{Clock, Effort, TestClock},
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use tasklumen_core::{
    history::{HistorySink, MemStore, UserMark},
    model::{
        CollectorState, DiskId, ProcId,
        raw::{RawCpu, RawDiskCounters, RawProc, RawProcs},
    },
    rules::{Frame, Thresholds, Verdict},
};

/// The sampler on the thread of the test, with a clock that the test moves.
struct Bench {
    shared: Arc<Shared>,
    clock: Arc<TestClock>,
    sampler: Sampler,
}

impl Bench {
    fn new(entries: Vec<Entry>) -> Self {
        Self::with_history(entries, MemStore::default())
    }

    fn with_history(entries: Vec<Entry>, history: impl HistorySink + Send + 'static) -> Self {
        let (shared, clock) = shared_and_clock();
        let judge = Judge::new(facts().unwrap(), Thresholds::default(), Box::new(history));
        let entries = &*entries.leak();
        let device = device::start(&shared, entries).unwrap();
        Self {
            sampler: Sampler::new(shared.clone(), entries, vec![device], judge),
            shared,
            clock,
        }
    }

    fn now(&self) -> Mono {
        self.shared.clock.now()
    }

    fn settle(&self) {
        let info = Some(Arc::new(StartInfo::default()));
        self.shared.wish(|wishes| wishes.settled = info);
    }

    /// What the thread does in this time. The clock jumps from one wake-up to the next.
    fn run(&mut self, ms: u64) {
        let end = self.now().0 + ms;
        loop {
            let next = self.sampler.tick().map_or(end, |next| next.0.min(end));
            self.clock.pass(next.saturating_sub(self.now().0));
            if next == end {
                return;
            }
        }
    }

    fn last(&self) -> (u64, Mono) {
        let snapshot = self.shared.latest().unwrap();
        (snapshot.seq, snapshot.at)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

/// A row of a fake, when it is due.
fn on(row: Row, work: impl Fn(&Turn<'_>) + Send + Sync + 'static) -> impl Fn(Option<&Turn<'_>>) {
    move |turn| {
        if let Some(turn) = turn.filter(|turn| turn.due(row)) {
            work(turn);
        }
    }
}

fn cpu() -> Entry {
    fake(
        Collector::Cpu,
        Role::Sampler,
        &[Row::Fast],
        on(Row::Fast, |turn| {
            turn.put(RawTick {
                cpu: turn.run(Collector::Cpu, || Ok(RawCpu::default())),
                ..RawTick::default()
            });
        }),
    )
}

/// So many cycles are one millisecond of one processor. It is much more than on a real PC, so that
/// the real cost of a test changes nothing.
const CYCLES_PER_MS: u64 = 1_000_000_000;

/// One process that keeps all four processors busy.
fn list() -> Entry {
    fake(
        Collector::Processes,
        Role::Sampler,
        &[Row::Sweep],
        on(Row::Sweep, |turn| {
            let cycles = turn.shared().clock.now().0 * 4 * CYCLES_PER_MS;
            let id = ProcId { pid: 8, start: 1 };
            let busy = RawProc {
                cycles,
                ..process(id)
            };
            turn.put(RawTick {
                procs: turn.run(Collector::Processes, || {
                    Ok(Arc::new(RawProcs {
                        rows: vec![busy],
                        ..RawProcs::default()
                    }))
                }),
                ..RawTick::default()
            });
        }),
    )
}

#[test]
fn the_second_reading_comes_quickly_and_then_everything_gets_its_usual_period() {
    let mut bench = Bench::new(vec![cpu(), list()]);
    let start = bench.now();
    let after = |ms| Some(Mono(start.0 + ms));
    assert_eq!(bench.sampler.tick(), after(150));
    assert_eq!(bench.last(), (1, start));
    bench.clock.pass(150);
    // From here on, everybody reads at the same moments.
    assert_eq!(bench.sampler.tick(), after(1000));
    assert_eq!(bench.last(), (2, Mono(start.0 + 150)));

    // Nothing is due yet, so there is nothing new to see.
    bench.clock.pass(500);
    assert_eq!(bench.sampler.tick(), after(1000));
    assert_eq!(bench.last().0, 2);
    bench.clock.pass(500);
    let (_, raw) = bench.sampler.read().unwrap();
    assert!(raw.cpu.is_some() && raw.procs.is_none());
}

/// Between the two lies whether a rate is right or a peak that never was.
#[test]
fn late_is_not_asleep() {
    let mut bench = Bench::new(vec![cpu(), list()]);
    bench.run(2000);
    let disk = DiskId {
        number: 0,
        generation: 1,
    };
    let something = |at| RawTick {
        disks: vec![(
            disk,
            Reading {
                at,
                data: Ok(RawDiskCounters::default()),
            },
        )],
        online: Some(Reading { at, data: Ok(true) }),
        ..RawTick::default()
    };

    // The thread could not run for 5 seconds.
    bench.shared.put(something(bench.now()));
    bench.clock.pass(5000);
    let (now, raw) = bench.sampler.read().unwrap();
    assert_eq!(raw.disks.len(), 1);
    assert_eq!(raw.cpu.as_ref().unwrap().at, now);
    assert_eq!(bench.shared.orders().awake_since, Mono(0));
    bench.sampler.conclude(now, raw);

    // The PC slept for 5 seconds. What nobody would report again stays.
    bench.shared.put(something(bench.now()));
    bench.clock.sleep(5000);
    let (now, raw) = bench.sampler.read().unwrap();
    assert!(raw.disks.is_empty() && raw.online.is_some());
    assert_eq!(now, bench.now());
    assert_eq!(bench.shared.orders().awake_since, now);
    bench.sampler.conclude(now, raw);

    // Windows reports it a moment later.
    bench.clock.pass(1000);
    bench.shared.report(Change::Resumed);
    bench.sampler.tick();
    assert_eq!(bench.shared.orders().awake_since, now);
    // A sleep that the clocks do not show counts too.
    bench.clock.pass(10_000);
    bench.shared.report(Change::Resumed);
    bench.sampler.tick();
    assert_eq!(bench.shared.orders().awake_since, bench.now());
}

#[test]
fn after_sleep_everything_is_read_at_once() {
    let mut bench = Bench::new(vec![cpu(), list()]);
    bench.run(2000);
    bench.sampler.tick();
    // The list of processes would come only in 3 seconds.
    bench.clock.sleep(60_000);
    let (_, raw) = bench.sampler.read().unwrap();
    assert!(raw.cpu.is_some() && raw.procs.is_some());
}

#[test]
fn the_pc_can_fall_asleep_between_two_readings() {
    let tired = Arc::new(AtomicBool::new(false));
    let sleeps = tired.clone();
    let second = on(Row::Fast, move |turn| {
        if sleeps.swap(false, Relaxed) {
            let Clock::Test(clock) = &turn.shared().clock else {
                unreachable!()
            };
            clock.sleep(60_000);
        }
    });
    let mut bench = Bench::new(vec![
        cpu(),
        fake(Collector::Memory, Role::Sampler, &[Row::Fast], second),
    ]);
    bench.run(2000);
    tired.store(true, Relaxed);
    let (now, raw) = bench.sampler.read().unwrap();
    assert_eq!((now, raw.cpu.clone()), (bench.now(), None));
    bench.sampler.conclude(now, raw);
    assert!(bench.sampler.tick().unwrap() > now);
    let last = bench.last();
    assert_eq!(last.1, now, "the next snapshot comes at once");
}

#[test]
fn a_mistake_in_a_collector_takes_nothing_else_away() {
    let broken = on(Row::Fast, |turn| {
        turn.put(RawTick {
            cpu: turn.run(Collector::Cpu, || panic!("a test")),
            ..RawTick::default()
        });
    });
    let mut bench = Bench::new(vec![
        fake(Collector::Cpu, Role::Sampler, &[Row::Fast], broken),
        list(),
    ]);
    for seq in 1..=3 {
        let (now, mut raw) = bench.sampler.read().unwrap();
        assert_eq!(raw.cpu.as_ref().unwrap().data, Err(Why::SourceFailed));
        if let Some(list) = &raw.procs {
            assert!(list.data.is_ok());
            bench.sampler.account(now, &mut raw);
            let cpu = raw.health.iter().find(|c| c.collector == Collector::Cpu);
            assert_eq!(cpu.unwrap().state, CollectorState::Off);
        }
        bench.sampler.conclude(now, raw);
        assert_eq!(bench.last().0, seq);
        bench.clock.pass(1000);
    }
}

/// A driver that never answers, on the thread that reads two disks.
#[test]
fn a_disk_that_hangs_stops_neither_the_snapshots_nor_the_other_disk() {
    let wall = Arc::new(Mutex::new(()));
    let hangs = Arc::new(AtomicBool::new(false));
    // Which disk was read, and whether that worked.
    let diary = Arc::new(Mutex::new(Vec::new()));
    let disks = {
        let (door, hangs, diary) = (wall.clone(), hangs.clone(), diary.clone());
        on(Row::Fast, move |turn| {
            for number in [0, 1] {
                let source = Source::of(Collector::Disks, number);
                let reading = turn.run(source, || {
                    if number == 0 && door.is_locked() {
                        hangs.store(true, Relaxed);
                        drop(door.lock());
                    }
                    Ok(RawDiskCounters::default())
                });
                if let Some(reading) = reading {
                    diary.lock().push((number, reading.data.is_ok()));
                }
            }
        })
    };
    let mut bench = Bench::new(vec![
        cpu(),
        list(),
        fake(Collector::Disks, Role::Device, &[Row::Fast], disks),
    ]);
    // The other thread cannot see that the clock of the test moved.
    let second = |bench: &mut Bench| {
        bench.clock.pass(1000);
        bench.shared.ring(Role::Device);
        bench.sampler.tick();
    };
    let until = |bench: &mut Bench, what: [(u64, bool); 2]| {
        diary.lock().clear();
        wait_for("reading", || {
            second(bench);
            what.iter().all(|reading| diary.lock().contains(reading))
        });
    };
    until(&mut bench, [(0, true), (1, true)]);

    let closed = wall.lock();
    wait_for("call that hangs", || {
        second(&mut bench);
        hangs.load(Relaxed)
    });
    let hangs_since = bench.now();
    for number in 1..=16 {
        second(&mut bench);
        assert_eq!(bench.last().1, bench.now());
        let table = &bench.sampler.planner.table;
        let outdated = table.outdated(Row::Fast, Some(hangs_since), bench.now());
        assert_eq!(outdated.is_some(), number > 3);
    }
    // Another thread has taken over, and it does not try the first disk again.
    until(&mut bench, [(0, false), (1, true)]);
    let spent = bench.shared.jobs.take();
    let first = spent.iter().find(|s| s.source.device == Some(0)).unwrap();
    assert_eq!(first.state, CollectorState::Stuck);

    // When the driver answers after all, the disk can be read again.
    drop(closed);
    until(&mut bench, [(0, true), (1, true)]);
}
#[test]
fn the_probe_slows_down_while_it_is_too_expensive() {
    let nothing = |_: Option<&Turn<'_>>| {};
    let mut bench = Bench::new(vec![
        cpu(),
        list(),
        fake(Collector::Gpu, Role::Watch, &[Row::Gpu], nothing),
    ]);
    bench.settle();
    bench.run(1000);
    let start = bench.now();
    let times = |bench: &Bench| bench.sampler.planner.table.stretched(Row::Gpu);
    // With four processors, 2 ms in a second are allowed while nobody looks.
    let spend = |bench: &mut Bench, ms_per_second: u64| {
        bench
            .shared
            .jobs
            .charge(Collector::Gpu, ms_per_second * CYCLES_PER_MS);
        bench.run(1000);
    };
    while times(&bench) == 1 {
        spend(&mut bench, 3);
    }
    let passed = bench.now().since(start).as_secs();
    assert!((10..=20).contains(&passed), "after {passed} s");
    assert_eq!(bench.shared.orders().table.stretched(Row::Gpu), 2);

    // Everybody can see it.
    let start = bench.now();
    bench.shared.jobs.charge(Collector::Gpu, CYCLES_PER_MS);
    bench.clock.pass(5000);
    let (now, mut raw) = bench.sampler.read().unwrap();
    bench.sampler.account(now, &mut raw);
    let gpu = raw.health.iter().find(|c| c.collector == Collector::Gpu);
    assert_eq!(gpu.unwrap().stretched, 2);
    while times(&bench) == 2 {
        spend(&mut bench, 0);
    }
    let passed = bench.now().since(start).as_secs();
    assert!((60..=80).contains(&passed), "after {passed} s");
}

#[test]
fn a_window_that_opens_does_not_wait_for_what_it_needs() {
    let mut bench = Bench::new(vec![cpu(), list()]);
    bench.settle();
    bench.run(3000);
    assert_eq!(bench.shared.effort(Role::Sampler), Effort::Eco);
    let before = bench.now();
    bench.shared.hurry();
    bench
        .shared
        .wish(|wishes| wishes.opening = Some((tasklumen_core::model::Consumer::Window, before)));
    bench.sampler.tick();
    // The last list of processes is older than a second.
    assert_eq!(bench.last().1, before);
    let table = &bench.shared.orders().table;
    assert_eq!(table.period(Row::Sweep), Some(Duration::from_secs(1)));
    assert_eq!(bench.shared.effort(Role::Sampler), Effort::Full);

    // The window never came.
    bench.run(11_000);
    let table = &bench.shared.orders().table;
    assert_eq!(table.period(Row::Sweep), Some(Duration::from_secs(5)));
    assert_eq!(bench.shared.effort(Role::Sampler), Effort::Eco);
}

/// Writes down what it gets, and has a mistake in the third snapshot.
#[derive(Clone, Default)]
struct Broken(Arc<Mutex<Vec<String>>>, Arc<AtomicU64>);

impl HistorySink for Broken {
    fn push(&mut self, frame: &Frame<'_>, _: &Verdict) {
        assert!(self.1.fetch_add(1, Relaxed) < 2, "a test");
        self.0.lock().push(format!("snapshot at {}", frame.now.0));
    }

    fn user_marked(&mut self, at: Mono, what: UserMark) {
        self.0.lock().push(format!("{what:?} at {}", at.0));
    }
}

#[test]
fn a_history_with_a_mistake_is_left_alone() {
    let history = Broken::default();
    let mut bench = Bench::with_history(vec![cpu()], history.clone());
    bench.sampler.tick();
    bench.shared.mark(Mono(5), UserMark::StillSlow);
    bench.run(5000);
    let expected = [
        "snapshot at 1000000",
        "StillSlow at 5",
        "snapshot at 1000150",
    ];
    assert_eq!(*history.0.lock(), expected);
    assert_eq!(history.1.load(Relaxed), 3);
    assert!(bench.last().0 > 4);
}
