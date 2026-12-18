//! Whoever asks gets the same answer, wherever the data is at this moment.

use super::{pc::Load, *};
use std::sync::atomic::AtomicI64;

const METRICS: [Metric; 15] = [
    Metric::Cpu,
    Metric::CpuLow,
    Metric::CpuLimit,
    Metric::MemAvailable,
    Metric::Commit,
    Metric::Paging,
    Metric::DiskBusy,
    Metric::DiskLatency,
    Metric::DiskRead,
    Metric::DiskWrite,
    Metric::Gpu,
    Metric::GpuMemory,
    Metric::NetReceive,
    Metric::NetSend,
    Metric::Resent,
];

const RESOURCES: [Resource; 5] = [
    Resource::Cpu,
    Resource::Memory,
    Resource::Io,
    Resource::Gpu,
    Resource::Net,
];

/// The file has whole numbers of these.
fn unit(metric: Metric) -> f32 {
    match metric {
        Metric::MemAvailable | Metric::Commit | Metric::GpuMemory => 1_048_576.,
        Metric::DiskRead | Metric::DiskWrite | Metric::NetReceive | Metric::NetSend => 1024.,
        // A mean of them also depends on the transfers, of which the file has whole numbers too.
        Metric::DiskLatency => 0.2,
        _ => 0.0001,
    }
}

fn app_unit(resource: Resource) -> f32 {
    match resource {
        Resource::Memory => 1_048_576.,
        Resource::Io | Resource::Net => 1024.,
        Resource::Cpu | Resource::Gpu => 0.0001,
    }
}

#[track_caller]
fn same_series(one: &Series, other: &Series, unit: f32, what: &str) {
    assert_eq!(one.step_s, other.step_s, "{what}");
    assert_eq!(one.points.len(), other.points.len(), "{what}");
    for ((t, value), (other_t, other_value)) in one.points.iter().zip(&other.points) {
        assert_eq!(t, other_t, "{what}");
        let is_near = match (value, other_value) {
            (Some(value), Some(other)) => (value - other).abs() <= unit * 1.01,
            (value, other) => value.is_none() && other.is_none(),
        };
        assert!(is_near, "{what} at {t}: {value:?} and {other_value:?}");
    }
}

#[track_caller]
fn same_uses(one: &[AppUse], other: &[AppUse], unit: f32, what: &str) {
    let names = |uses: &[AppUse]| -> Vec<_> {
        let facts = |app: &AppUse| (app.key.clone(), app.name.clone(), app.kind, app.cov_s);
        uses.iter().map(facts).collect()
    };
    assert_eq!(names(one), names(other), "{what}");
    for (app, other) in one.iter().zip(other) {
        assert!((app.mean - other.mean).abs() <= unit * 1.01, "{what}");
    }
}

/// `lost` is the number of times at which the rest of a second or of a KiB was lost, because the
/// program ended.
#[track_caller]
fn same_totals(one: &[AppTotal], other: &[AppTotal], lost: u64) {
    let sorted = |totals: &[AppTotal]| {
        let mut totals = totals.to_vec();
        totals.sort_by(|one, other| one.key.cmp(&other.key));
        totals
    };
    let (one, other) = (sorted(one), sorted(other));
    assert_eq!(one.len(), other.len());
    let near = |one: u64, other: u64, unit: u64| one.abs_diff(other) <= unit * (lost + 1);
    for (one, other) in one.iter().zip(&other) {
        assert_eq!((&one.key, &one.name), (&other.key, &other.name));
        assert!(
            near(one.cov_s.into(), other.cov_s.into(), 1),
            "{one:?} {other:?}"
        );
        assert!(near(one.cpu_ms, other.cpu_ms, 1), "{one:?} {other:?}");
        assert!(near(one.io, other.io, 1024), "{one:?} {other:?}");
        let bytes = |total: &AppTotal| total.net.map_or(0, |net| net.metered);
        assert!(near(bytes(one), bytes(other), 1024), "{one:?} {other:?}");
    }
}

impl Bench {
    /// The store, and whoever opens the file, must say the same as one that has everything in
    /// memory.
    #[track_caller]
    pub(super) fn compare(&self, restarts: u64) {
        self.compare_with(
            &self.store,
            &[50 * MINUTE, HOUR, 5 * HOUR, 3 * DAY],
            restarts,
        );
        self.save();
        assert!(self.is_in_use(), "{:?}", self.store.status());
        // The file has no seconds of the single apps, and the minute that now begins takes the place
        // of the one an hour before.
        self.compare_with(&self.reader(), &[5 * HOUR, 3 * DAY], restarts);
        let range = self.last(50 * MINUTE);
        for metric in METRICS {
            let (file, model) = (
                self.reader().series(metric, range, 5000),
                self.model.series(metric, range, 5000),
            );
            same_series(&file, &model, unit(metric), metric.name());
        }
    }

    #[track_caller]
    pub(super) fn compare_with(&self, store: &dyn HistoryRead, lengths: &[i64], restarts: u64) {
        let model = &self.model;
        assert_eq!(store.recorded_until(), model.recorded_until());
        for length in lengths {
            let range = self.last(*length);
            for metric in METRICS {
                for points in [70, 5000] {
                    let what = format!("{} of {length} s", metric.name());
                    let (one, other) = (
                        store.series(metric, range, points),
                        model.series(metric, range, points),
                    );
                    same_series(&one, &other, unit(metric), &what);
                }
            }
            // The seconds of the apps are gone after a restart. So what the store says about the
            // last hour comes from a coarser tier.
            let has_seconds = restarts == 0 || *length > HOUR;
            for by in RESOURCES.into_iter().filter(|_| has_seconds) {
                let unit = app_unit(by);
                let what = format!("{by:?} of {length} s");
                for app in &self.pc.apps {
                    let (one, other) = (
                        store.app_series(&app.key(), by, range, 300),
                        model.app_series(&app.key(), by, range, 300),
                    );
                    same_series(&one, &other, unit, &what);
                }
                let (one, other) = (store.top_apps(range, by, 5), model.top_apps(range, by, 5));
                same_uses(&one, &other, unit, &what);
            }
            same_totals(&store.app_totals(range), &model.app_totals(range), restarts);
            assert_eq!(store.verdicts(range), model.verdicts(range));
            let (one, other) = (store.minutes(range), model.minutes(range));
            assert_eq!(one.len(), other.len());
            for (one, other) in one.iter().zip(&other) {
                assert_eq!((one.t, one.cov_s), (other.t, other.cov_s));
                for metric in METRICS {
                    let near = match (one.get(metric), other.get(metric)) {
                        (Some(one), Some(other)) => (one - other).abs() <= unit(metric) * 1.01,
                        (one, other) => one.is_none() && other.is_none(),
                    };
                    assert!(near, "{} of the minute {}", metric.name(), one.t);
                }
            }
            if restarts == 0 {
                assert_eq!(store.runs(range), model.runs(range));
            }
        }
    }
}

/// Something else happens on the PC.
fn change(pc: &mut Pc, dice: &mut Dice) {
    pc.cpu = Some(dice.share());
    pc.low = pc.cpu.map(|cpu| cpu * dice.share());
    let transfers = dice.between(1, 500) as f32;
    pc.disk = (
        dice.share(),
        dice.between(1, 90_000) as f32 / 1000.,
        transfers,
    );
    pc.received = dice.between(0, 10_000_000) as f32;
    for (place, app) in pc.apps.iter_mut().enumerate() {
        // Never two with nearly the same value, because then their order is a matter of rounding.
        app.cpu = (place as f32 + dice.share() * 0.5) / 100.;
        app.memory = (200 * (place as u64 + 1) + dice.next() % 100) << 20;
        app.io = (100_000 * place as i64 + dice.between(0, 50_000)) as f32;
        app.net = (300_000 * place as i64 + dice.between(0, 90_000)) as f32;
    }
}

#[test]
fn the_file_and_the_memory_say_the_same() {
    let mut dice = Dice(1);
    let mut bench = Bench::new();
    bench.pc.apps = ["a.exe", "b.exe", "c.exe"]
        .map(|name| Load::new(name, 0.))
        .into();
    for round in 0..40 {
        change(&mut bench.pc, &mut dice);
        bench.record(dice.between(20, 900));
        match round % 8 {
            1 => bench.pc.apps.push(Load::new(&format!("{round}.exe"), 0.)),
            2 => bench.verdict = pc::headline("a.exe"),
            3 => bench.verdict = Verdict::checking(),
            // A sensor fails for a while.
            5 => {
                bench.pc.cpu = None;
                bench.record(700);
            }
            // The PC sleeps.
            7 => bench.pc.wait(dice.between(400, 5000) as u64 * 1000),
            _ => {}
        }
        if round % 10 == 9 {
            bench.compare(0);
        }
    }
    assert!(bench.is_in_use());
    assert!(bench.store.verdicts(bench.last(3 * DAY)).len() > 3);
    assert_eq!(bench.store.gaps(bench.last(3 * DAY)).len(), 5);
}

#[test]
fn a_restart_changes_nothing() {
    let mut dice = Dice(2);
    let mut bench = Bench::new();
    bench.pc.apps = ["a.exe", "b.exe", "c.exe"]
        .map(|name| Load::new(name, 0.))
        .into();
    for round in 1..=30 {
        change(&mut bench.pc, &mut dice);
        bench.record(dice.between(20, 600));
        // An app that is only in one part of a bucket counts as 0 in the other one.
        match round % 4 {
            1 => bench.pc.apps.push(Load::new(&format!("{round}.exe"), 0.)),
            2 => drop(bench.pc.apps.pop()),
            _ => {}
        }
        let seconds = dice.between(0, 200);
        bench.restart(|pc| pc.wait(seconds as u64 * 1000));
        if round % 10 == 0 {
            bench.compare(round);
        }
    }
    // Both parts of a bucket are in it, and none is there twice.
    let minutes = bench.store.minutes(bench.last(3 * DAY));
    let hour = TimeRange {
        start: START,
        end: START + HOUR,
    };
    let inside = minutes.iter().filter(|minute| minute.t < hour.end);
    let covered: i64 = inside.map(|minute| i64::from(minute.cov_s)).sum();
    let recorded: i64 = bench
        .store
        .runs(hour)
        .iter()
        .map(|run| run.end - run.start)
        .sum();
    assert!((covered - recorded).abs() <= 30, "{covered} {recorded}");
}

#[test]
fn a_clock_that_is_set_back_adds_to_the_same_buckets() {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.2);
    bench.pc.apps = vec![Load::new("always.exe", 0.1), Load::new("before.exe", 0.06)];
    bench.record(2 * HOUR);
    bench.pc.unix_ms -= HOUR * 1000;
    bench.pc.cpu = Some(0.6);
    bench.pc.apps[1] = Load::new("after.exe", 0.4);
    bench.record(30 * MINUTE);
    bench.compare(0);
    let both = bench.store.minutes(TimeRange {
        start: START + HOUR,
        end: START + HOUR + 30 * MINUTE,
    });
    assert_eq!(both.len(), 30);
    for minute in both {
        assert_eq!(minute.cov_s, 60);
        assert!((minute.get(Metric::Cpu).unwrap() - 0.4).abs() < 0.001);
    }
}

#[test]
fn what_was_recorded_before_the_file_was_open_goes_into_it() {
    let mut bench = Bench::in_memory(Pc::new(START));
    bench.pc.cpu = Some(0.3);
    bench.pc.apps = vec![Load::new("early.exe", 0.2)];
    bench.record(10 * MINUTE);
    assert_eq!(bench.store.status(), Status::default());
    assert!(!bench.file().exists());
    bench.attach().unwrap();
    bench.record(MINUTE);
    bench.compare(0);
    assert_eq!(bench.reader().recorded_since(), Some(START));
}

#[test]
fn a_gap_says_why_it_is_there() {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    let mut expected = Vec::new();
    let mut gap = |from: i64, to: i64, why| {
        expected.push((
            TimeRange {
                start: from,
                end: to,
            },
            why,
        ))
    };
    bench.record(100);

    bench.store.pause();
    let from = bench.now();
    bench.record(600);
    bench.store.resume();
    let to = bench.now() + 1;
    bench.record(100);
    gap(from, to, "paused");

    let from = bench.now();
    bench.pc.wait(1000 * 1000);
    bench.record(100);
    gap(from, bench.now() - 100, "asleep");

    // It crashed, and somebody started it again later.
    let from = bench.now();
    bench.restart(|pc| pc.wait(500 * 1000));
    gap(from, bench.now(), "not-running");
    bench.record(100);

    // Windows shut down. After the next start it took a minute until the program ran.
    let from = bench.now();
    bench.restart(|pc| pc.off(5000));
    gap(from, bench.now() - 60, "pc-off");
    gap(bench.now() - 60, bench.now(), "not-running");
    bench.record(100);

    // The user closed it, and after that nobody knows what the PC did.
    let from = bench.now();
    bench.store.quit();
    bench.restart(|pc| pc.off(7000));
    gap(from, bench.now(), "not-running");
    bench.record(100);

    bench.save();
    let range = bench.last(DAY);
    let all = bench.store.gaps(range);
    assert_eq!(bench.reader().gaps(range), all);
    let names = |gaps: &[Gap]| gaps.iter().map(|(_, why)| *why).collect::<Vec<_>>();
    assert_eq!(names(&all[1..]), names(&expected), "{all:?}");
    for ((found, why), (expected, _)) in all[1..].iter().zip(&expected) {
        let is_near = |one: i64, other: i64| (one - other).abs() <= 1;
        let is_right = is_near(found.start, expected.start) && is_near(found.end, expected.end);
        assert!(is_right, "{why}: {found:?} and not {expected:?}");
    }
    // Nothing of that is a zero, and the time before the first start is a gap too.
    let series = bench.store.series(Metric::Cpu, range, 5000);
    assert!(
        series
            .points
            .iter()
            .flat_map(|(_, value)| value)
            .all(|value| *value > 0.4)
    );
}

#[test]
fn nobody_sees_a_second_twice_or_not_at_all() {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    bench.pc.apps = vec![Load::new("a.exe", 0.25)];
    bench.record(10 * MINUTE);
    let always = TimeRange {
        start: START - DAY,
        end: START + DAY,
    };
    let recorded = AtomicI64::new(bench.now());
    let (store, is_over) = (bench.store.clone(), AtomicBool::new(false));
    std::thread::scope(|scope| {
        let questions = scope.spawn(|| {
            let mut count = 0;
            while !is_over.load(Ordering::Acquire) {
                let before = recorded.load(Ordering::Acquire);
                let minutes = store.minutes(always);
                let over = (before - START) / MINUTE;
                assert!(minutes.len() as i64 >= over);
                for (minute, t) in minutes.iter().zip((START..).step_by(60)) {
                    let is_over = t < START + over * MINUTE;
                    assert_eq!(
                        (minute.t, minute.cov_s == 60),
                        (t, is_over || minute.cov_s == 60)
                    );
                    assert_eq!(minute.get(Metric::Cpu), Some(0.5));
                }
                let before = recorded.load(Ordering::Acquire);
                let totals = store.app_totals(always);
                let after = recorded.load(Ordering::Acquire) + 1;
                let used = |until: i64| (until - START) as u64 * 1000;
                let cpu_ms = totals[0].cpu_ms;
                assert!((used(before)..=used(after)).contains(&cpu_ms), "{cpu_ms}");
                assert_eq!(store.runs(always).len(), 1);
                count += 1;
            }
            count
        });
        for _ in 0..120 {
            for _ in 0..30 {
                let snapshot = bench.pc.after(1000);
                bench.push(&Frame::from(&snapshot));
                recorded.store(bench.now(), Ordering::Release);
            }
            bench.save();
        }
        is_over.store(true, Ordering::Release);
        assert!(questions.join().unwrap() > 50);
    });
    bench.compare(0);
}
