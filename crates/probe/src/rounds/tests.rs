use super::*;
use crate::{
    options::StartInfo,
    shared::{Role, tests::shared_and_clock},
    win::TestClock,
};
use parking_lot::Mutex;
use tasklumen_core::model::{Collector, CollectorState, Pace, SignalSet};

/// A collector that does what a test wants.
struct Fake(Arc<Work>);

/// With `None` it rests.
type Work = dyn Fn(Option<&Turn<'_>>) + Send + Sync;

impl Collect for Fake {
    fn collect(&mut self, turn: &Turn<'_>) {
        (self.0)(Some(turn));
    }

    fn rest(&mut self) {
        (self.0)(None);
    }
}

/// An entry that is there from the first moment on. It is never freed, like those of the program.
pub(crate) fn fake(
    collector: Collector,
    role: Role,
    rows: &'static [Row],
    work: impl Fn(Option<&Turn<'_>>) + Send + Sync + 'static,
) -> Entry {
    let work = Arc::new(work);
    Entry {
        collector,
        role,
        rows,
        signals: SignalSet::EMPTY,
        changes: &[],
        early: true,
        on_bell: false,
        make: Box::leak(Box::new(move || -> Box<dyn Collect> {
            Box::new(Fake(work.clone()))
        })),
    }
}

/// What the collectors of a test did, in this order.
#[derive(Clone, Default)]
struct Diary(Arc<Mutex<Vec<&'static str>>>);

impl Diary {
    fn write(&self, what: &'static str) {
        self.0.lock().push(what);
    }

    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock())
    }
}

/// Collectors on the thread of the test.
struct Stage {
    shared: Arc<Shared>,
    clock: Arc<TestClock>,
    rounds: Rounds,
}

impl Stage {
    fn new(entries: Vec<Entry>) -> Self {
        let (shared, clock) = shared_and_clock();
        let rounds = Rounds::new(&*entries.leak(), &shared);
        Self {
            shared,
            clock,
            rounds,
        }
    }

    fn order(&self, change: impl FnOnce(&mut Orders)) {
        let mut orders = Orders::clone(&self.shared.orders());
        change(&mut orders);
        self.shared.give(orders);
    }

    /// Nothing runs but this.
    fn plan(&self, rows: &[(Row, u64)]) {
        let now = self.shared.clock.now();
        self.order(|orders| {
            for row in Row::ALL {
                if !matches!(row, Row::Push | Row::Once) {
                    let period = rows.iter().find(|(other, _)| other == row);
                    let pace = period.map_or(Pace::Idle, |(_, seconds)| {
                        Pace::Every(Duration::from_secs(*seconds))
                    });
                    orders.table.set(now, *row, pace);
                }
            }
        });
    }

    fn run(&mut self, woken: Woken) -> bool {
        let changes = [Role::Device, Role::Worker].map(|role| self.shared.changes(role));
        let mut somebody = false;
        for changes in changes {
            let caller = Caller::Sampler(&self.shared);
            somebody |= self.rounds.run(caller, changes, woken, || {});
        }
        somebody
    }
}

#[test]
fn most_of_them_wait_for_the_end_of_the_start() {
    let diary = Diary::default();
    let [early, late] = [diary.clone(), diary.clone()];
    let mut stage = Stage::new(vec![
        fake(Collector::Disks, Role::Device, &[Row::Once], move |_| {
            early.write("early");
        }),
        Entry {
            early: false,
            ..fake(Collector::Identity, Role::Worker, &[Row::Once], move |_| {
                late.write("late");
            })
        },
    ]);
    assert!(stage.run(Woken::Time));
    assert_eq!(diary.take(), ["early"]);
    assert!(!stage.run(Woken::Bell));
    assert_eq!(stage.rounds.next(), None);
    stage.order(|orders| orders.settled = Some(Arc::new(StartInfo::default())));
    assert!(stage.run(Woken::Bell));
    assert_eq!(diary.take(), ["late"]);
}

#[test]
fn each_turn_says_what_is_due() {
    let diary = Diary::default();
    let own = diary.clone();
    let work = move |turn: Option<&Turn<'_>>| {
        let turn = turn.unwrap();
        for (row, name) in [
            (Row::Fast, "fast"),
            (Row::Space, "space"),
            (Row::Once, "once"),
        ] {
            if turn.due(row) {
                own.write(name);
            }
        }
    };
    let rows = &[Row::Fast, Row::Space, Row::Once];
    let mut stage = Stage::new(vec![Entry {
        changes: &[Change::Volumes],
        ..fake(Collector::Volumes, Role::Device, rows, work)
    }]);
    stage.plan(&[(Row::Fast, 1), (Row::Space, 30)]);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["fast", "space", "once"]);
    assert_eq!(stage.rounds.next(), Some(Mono(1_001_000)));
    stage.clock.pass(1000);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["fast"]);

    // After a change everything is read again, also what has no period.
    stage.shared.report(Change::Volumes);
    stage.clock.pass(500);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["fast", "space", "once"]);

    // After sleep only what has one, because Windows reports the rest.
    stage.clock.sleep(600_000);
    let now = stage.shared.clock.now();
    stage.order(|orders| orders.awake_since = now);
    stage.run(Woken::Bell);
    assert_eq!(diary.take(), ["fast", "space"]);
}

#[test]
fn the_bell_gives_a_turn_only_to_who_listens_and_is_needed() {
    let diary = Diary::default();
    let [deaf, listens, idle] = [diary.clone(), diary.clone(), diary.clone()];
    let on_bell = |entry| Entry {
        on_bell: true,
        ..entry
    };
    let mut stage = Stage::new(vec![
        fake(Collector::Windows, Role::Watch, &[Row::Push], move |_| {
            deaf.write("deaf");
        }),
        on_bell(fake(
            Collector::Events,
            Role::Watch,
            &[Row::Push],
            move |turn| {
                let due = turn.unwrap().due(Row::Push);
                listens.write(if due { "first" } else { "again" });
            },
        )),
        on_bell(fake(
            Collector::Columns,
            Role::Watch,
            &[Row::Columns],
            move |_| {
                idle.write("idle");
            },
        )),
    ]);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["deaf", "first"]);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), [""; 0]);
    assert!(stage.run(Woken::Bell));
    // The stage runs them twice, once for each thread that has changes.
    assert_eq!(diary.take(), ["again", "again"]);
}

#[test]
fn who_is_not_needed_rests_once() {
    let diary = Diary::default();
    let own = diary.clone();
    let work = move |turn: Option<&Turn<'_>>| own.write(turn.map_or("rest", |_| "read"));
    let mut stage = Stage::new(vec![fake(
        Collector::PageCounters,
        Role::Device,
        &[Row::PagePdh],
        work,
    )]);
    // Nobody has needed it yet, so there is nothing to close.
    stage.run(Woken::Time);
    assert_eq!(stage.rounds.next(), None);
    stage.plan(&[(Row::PagePdh, 1)]);
    stage.run(Woken::Bell);
    assert_eq!(diary.take(), ["read"]);

    stage.plan(&[]);
    stage.run(Woken::Bell);
    stage.clock.pass(29_000);
    stage.run(Woken::Bell);
    assert_eq!(diary.take(), [""; 0]);
    // It wakes the thread for that.
    assert_eq!(stage.rounds.next(), Some(Mono(1_030_000)));
    stage.clock.pass(1000);
    stage.run(Woken::Time);
    stage.clock.pass(60_000);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["rest"]);
    assert_eq!(stage.rounds.next(), None);

    stage.plan(&[(Row::PagePdh, 1)]);
    stage.run(Woken::Bell);
    assert_eq!(diary.take(), ["read"]);
}

#[test]
fn what_did_not_work_is_tried_again_later() {
    let diary = Diary::default();
    let own = diary.clone();
    let work = move |turn: Option<&Turn<'_>>| {
        own.write("read");
        turn.unwrap().again(Duration::from_secs(600));
    };
    let mut stage = Stage::new(vec![fake(
        Collector::Hardware,
        Role::Worker,
        &[Row::Once],
        work,
    )]);
    stage.run(Woken::Time);
    assert_eq!(stage.rounds.next(), Some(Mono(1_600_000)));
    stage.clock.pass(600_000);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["read", "read"]);
}

#[test]
fn a_change_is_not_lost_while_a_source_rests() {
    let works = Arc::new(Mutex::new(false));
    let diary = Diary::default();
    let (own, source) = (diary.clone(), works.clone());
    let work = move |turn: Option<&Turn<'_>>| {
        let reading = turn.unwrap().run(Collector::Internet, || {
            if *source.lock() {
                Ok(())
            } else {
                Err(Why::SourceFailed)
            }
        });
        let worked = reading.unwrap().data.is_ok();
        own.write(if worked { "works" } else { "fails" });
    };
    let mut stage = Stage::new(vec![Entry {
        changes: &[Change::Internet],
        ..fake(Collector::Internet, Role::Worker, &[Row::Push], work)
    }]);
    // Windows reports nothing, but it is tried again all the same.
    stage.run(Woken::Time);
    assert_eq!(stage.rounds.next(), Some(Mono(1_060_000)));
    for _ in 0..7 {
        stage.clock.pass(60_000);
        stage.run(Woken::Time);
    }
    assert_eq!(diary.take(), ["fails"; 8]);
    *works.lock() = true;
    stage.shared.report(Change::Internet);
    stage.clock.pass(5000);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["works"]);
    assert_eq!(stage.rounds.next(), None);
}

/// Changes two numbers one after the other, and has a mistake between them with the first disk.
#[derive(Default)]
struct Halves(u32, u32);

impl Collect for Halves {
    fn collect(&mut self, turn: &Turn<'_>) {
        for disk in 0..3 {
            turn.run(Source::of(Collector::Disks, disk), || {
                assert_eq!(self.0, self.1);
                self.0 += 1;
                assert_ne!(disk, 0, "a test");
                self.1 += 1;
                Ok(())
            });
        }
    }
}

#[test]
fn nobody_goes_on_with_what_a_mistake_left_behind() {
    let mut stage = Stage::new(vec![Entry {
        make: &|| Box::<Halves>::default(),
        ..fake(Collector::Disks, Role::Device, &[Row::Fast], |_| {})
    }]);
    stage.plan(&[(Row::Fast, 1)]);
    for _ in 0..3 {
        stage.run(Woken::Time);
        stage.clock.pass(1000);
    }
    let spent = stage.shared.jobs.take();
    let states: Vec<_> = spent.iter().map(|s| (s.runs, s.state)).collect();
    let (off, works) = (CollectorState::Off, CollectorState::Working);
    assert_eq!(states, [(1, off), (2, works), (2, works)]);
}

#[test]
fn a_mistake_between_the_calls_stops_only_this_collector() {
    let diary = Diary::default();
    let [first, second] = [diary.clone(), diary.clone()];
    let mut stage = Stage::new(vec![
        fake(Collector::Gpu, Role::Device, &[Row::Fast], move |_| {
            first.write("broken");
            panic!("a test");
        }),
        fake(Collector::Disks, Role::Device, &[Row::Fast], move |_| {
            second.write("fine");
        }),
    ]);
    stage.plan(&[(Row::Fast, 1)]);
    stage.run(Woken::Time);
    stage.clock.pass(1000);
    stage.run(Woken::Time);
    assert_eq!(diary.take(), ["broken", "fine", "fine"]);
    let spent = stage.shared.jobs.take();
    assert_eq!(spent[0].source, Collector::Gpu.into());
    assert_eq!(spent[0].state, CollectorState::Off);

    // A thread that takes over does not try it again either.
    let entries = vec![fake(Collector::Gpu, Role::Device, &[Row::Fast], |_| {
        unreachable!("it is off");
    })];
    stage.rounds = Rounds::new(&*entries.leak(), &stage.shared);
    stage.run(Woken::Time);
}

#[test]
fn somebody_who_waits_gets_a_chance_after_every_turn() {
    let diary = Diary::default();
    let [first, second, between] = [diary.clone(), diary.clone(), diary.clone()];
    let mut stage = Stage::new(vec![
        fake(Collector::Identity, Role::Worker, &[Row::Once], move |_| {
            first.write("first");
        }),
        fake(Collector::Hardware, Role::Worker, &[Row::Once], move |_| {
            second.write("second");
        }),
    ]);
    let run = |stage: &mut Stage| {
        let caller = Caller::Sampler(&stage.shared);
        let between = || between.write("answer");
        stage
            .rounds
            .run(caller, Changes::default(), Woken::Time, between);
        diary.take()
    };
    assert_eq!(
        run(&mut stage),
        ["answer", "first", "answer", "second", "answer"]
    );
    assert_eq!(run(&mut stage), ["answer"]);
}

#[test]
fn a_report_of_windows_does_not_keep_the_probe_alive() {
    let reporter = Arc::new(Mutex::new(None));
    let place = reporter.clone();
    let work = move |turn: Option<&Turn<'_>>| {
        let report = turn.unwrap().reporter(Change::Sessions);
        *place.lock() = Some(Box::new(report) as Box<dyn Fn() + Send + Sync>);
    };
    let mut stage = Stage::new(vec![fake(
        Collector::Sessions,
        Role::Worker,
        &[Row::Once],
        work,
    )]);
    stage.run(Woken::Time);
    let report = reporter.lock().take().unwrap();
    report();
    assert!(stage.shared.next_change(Role::Worker).is_some());
    let shared = Arc::downgrade(&stage.shared);
    drop(stage);
    assert!(shared.upgrade().is_none());
    report();
}
