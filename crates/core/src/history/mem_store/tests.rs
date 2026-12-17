use super::*;
use crate::{
    history::{
        AppMeans,
        downsample::testing::{Load, Pc},
    },
    model::AppKind,
    rules::{Args, RuleId, VariantId},
};
use std::{collections::BTreeMap, time::Duration};

const START: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// The last seconds before `now`.
fn last(seconds: u64, now: i64) -> TimeRange {
    TimeRange::last(Duration::from_secs(seconds), now)
}

fn range(start: i64, end: i64) -> TimeRange {
    TimeRange { start, end }
}

fn start(pc: &mut Pc) -> MemStore {
    let mut store = MemStore::default();
    store.push(&Frame::from(&pc.first()), &Verdict::checking());
    store
}

fn record(pc: &mut Pc, store: &mut MemStore, seconds: u64) {
    pc.record(seconds, |frame, verdict| store.push(frame, verdict));
}

#[test]
fn it_answers_about_the_time_since_the_start() {
    let mut pc = Pc::new(500, START);
    pc.cpu = Some(0.25);
    pc.apps = vec![Pc::load("a.exe", 0.2), Pc::load("b.exe", 0.05)];
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 1200);
    let now = START + 1200;
    assert_eq!(store.recorded_until(), Some(now));

    // The hour before has a gap where nobody measured.
    let series = store.series(Metric::Cpu, last(3600, now), 3600);
    assert_eq!((series.step_s, series.points.len()), (1, 3600));
    let measured = series.points.iter().filter(|(_, value)| value.is_some());
    assert_eq!(measured.count(), 1200);
    assert_eq!(series.points[2400], (START, Some(0.25)));

    let minutes = store.minutes(last(3600, now));
    assert_eq!(minutes.len(), 20);
    assert_eq!((minutes[0].t, minutes[0].cov_s), (START, 60));
    // The minute that is not over yet is not in the list.
    assert_eq!(store.minutes(range(START, now - 1)).len(), 19);

    let top = store.top_apps(last(3600, now), Resource::Cpu, 1);
    assert_eq!((&*top[0].name, top[0].cov_s), ("a.exe", 1200));
    assert!((top[0].mean - 0.2).abs() < 1e-5);
    let totals = store.app_totals(last(60, now));
    assert_eq!((&*totals[0].name, totals[0].cpu_ms), ("a.exe", 960_000));
    assert_eq!(store.runs(last(3600, now)), [range(START, now)]);
}

#[test]
fn a_past_that_somebody_made_up_goes_on_with_the_real_one() {
    let app = |name: &str, value| AppMeans {
        key: AppKey::of_program(None, name),
        name: name.into(),
        kind: if name == "*" {
            AppKind::Others
        } else {
            AppKind::App
        },
        values: vec![(Resource::Cpu, value)],
    };
    let bucket = |t: i64| Past::Bucket {
        step_s: 60,
        bucket: Bucket {
            t,
            cov_s: 60,
            values: vec![(Metric::Cpu, 0.5)],
        },
        apps: vec![app("a.exe", 0.4), app("*", 0.1)],
    };
    let day = Past::Day {
        start: START.div_euclid(DAY) * DAY,
        total: AppTotal {
            key: AppKey::of_program(None, "a.exe"),
            name: "a.exe".into(),
            kind: AppKind::App,
            publisher: None,
            cov_s: 2400,
            cpu_ms: 1000,
            io: 0,
            net: None,
        },
    };
    let verdict = StoredVerdict {
        t_start: START - 1000,
        t_end: Some(START - 900),
        rule: Some(RuleId::R04),
        variant: VariantId::ThrottleHeat,
        app: None,
        args: Args::default(),
        score: 30.,
        user: None,
    };
    let past = (1..=40).rev().map(|minute| bucket(START - minute * 60));
    let past = past.chain([
        day,
        Past::Verdict(verdict.clone()),
        Past::Run(range(START - 2400, START)),
    ]);
    let mut store = MemStore::with_past(past);
    assert_eq!(store.recorded_until(), Some(START));
    assert_eq!(store.minutes(last(3600, START)).len(), 40);

    let mut pc = Pc::new(500, START);
    pc.cpu = Some(0.1);
    pc.apps = vec![Pc::load("a.exe", 0.1)];
    store.push(&Frame::from(&pc.first()), &Verdict::checking());
    record(&mut pc, &mut store, 1200);
    let hour = last(3600, START + 1200);
    let minutes = store.minutes(hour);
    assert_eq!(minutes.len(), 60);
    let cpu: Vec<_> = minutes
        .iter()
        .filter_map(|minute| minute.get(Metric::Cpu))
        .collect();
    assert_eq!((cpu[39], cpu[40]), (0.5, 0.1));
    assert_eq!(store.verdicts(hour), [verdict]);
    assert_eq!(store.runs(hour), [hour]);
    let totals = store.app_totals(hour);
    assert_eq!((totals[0].cov_s, totals[0].cpu_ms), (3600, 1000 + 480_000));
    let top = store.top_apps(hour, Resource::Cpu, 5);
    assert_eq!((top.len(), top[0].cov_s), (1, 3600));
    assert!((top[0].mean - 0.3).abs() < 1e-5);
}

#[test]
fn the_age_counts_and_not_the_calendar() {
    let mut pc = Pc::new(500, START);
    pc.cpu = Some(0.25);
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 1200);
    // For ten minutes the calendar is two years ahead.
    pc.unix_ms += 730 * DAY * 1000;
    record(&mut pc, &mut store, 600);
    pc.unix_ms -= 730 * DAY * 1000;
    record(&mut pc, &mut store, 1200);
    let now = START + 3000;
    let seconds = |store: &MemStore, range| store.parts(1, range).len() as i64;
    assert_eq!(seconds(&store, range(START, now)), 2400);
    // Two hours later only the last hour has its seconds, and the minutes are still there.
    record(&mut pc, &mut store, 7200);
    let now = now + 7200;
    let kept = seconds(&store, range(START, now));
    assert!((3600..3780).contains(&kept), "{kept}");
    assert_eq!(store.minutes(range(START, now)).len(), 160);
    assert!(store.parts(1, range(now, i64::MAX)).is_empty());

    store.keep_for(3600);
    let kept = store.minutes(range(START, now)).len();
    assert!((60..=62).contains(&kept), "{kept}");
}

#[test]
fn a_past_that_is_too_old_is_dropped() {
    let bucket = |days: i64| Past::Bucket {
        step_s: 300,
        bucket: Bucket {
            t: START - days * DAY,
            cov_s: 300,
            values: vec![(Metric::Cpu, 0.5)],
        },
        apps: Vec::new(),
    };
    let mut store = MemStore::with_past([31, 29, 1].map(bucket));
    let mut pc = Pc::new(500, START);
    store.push(&Frame::from(&pc.first()), &Verdict::checking());
    assert_eq!(store.parts(300, range(0, START)).len(), 2);
}

/// What a store with a file does with the parts.
#[derive(Default)]
struct File {
    rows: BTreeMap<(u32, i64), Part>,
    /// What it had of a bucket before anything was added that is still in memory too.
    bases: BTreeMap<(u32, i64), Option<Part>>,
    days: Vec<AppTotal>,
}

impl File {
    /// More can happen while it writes.
    fn save(&mut self, store: &mut MemStore, meanwhile: impl FnOnce(&mut MemStore)) {
        let unsaved = store.unsaved();
        meanwhile(store);
        for part in unsaved.parts.iter().filter(|part| part.step_s > 1) {
            let key = (part.step_s, part.t);
            let base = self.bases.entry(key);
            let base = base.or_insert_with(|| self.rows.get(&key).cloned());
            let whole = base.as_ref().map(|base| base.merge(part));
            self.rows.insert(key, whole.unwrap_or_else(|| part.clone()));
        }
        self.days
            .extend(unsaved.days.iter().map(|(_, total)| total.clone()));
        let here = store.saved(&unsaved);
        self.bases.retain(|key, _| here.contains(key));
    }
}

#[test]
fn a_file_gets_everything_once() {
    let mut pc = Pc::new(500, START);
    pc.apps = vec![Load {
        io: 3000.,
        ..Pc::load("a.exe", 0.2)
    }];
    let mut store = MemStore::default();
    let mut reference = MemStore::default();
    let first = pc.first();
    store.push(&Frame::from(&first), &Verdict::checking());
    reference.push(&Frame::from(&first), &Verdict::checking());
    let mut file = File::default();
    let mut both = |pc: &mut Pc, store: &mut MemStore, seconds, cpu| {
        pc.cpu = Some(cpu);
        pc.record(seconds, |frame, verdict| {
            store.push(frame, verdict);
            reference.push(frame, verdict);
        });
    };
    for round in 0..10 {
        let cpu = round as f32 / 10.;
        both(&mut pc, &mut store, 70, cpu);
        match round % 4 {
            0 => file.save(&mut store, |_| ()),
            1 => {
                store.unsaved();
                store.not_saved();
            }
            2 => file.save(&mut store, |store| both(&mut pc, store, 50, cpu)),
            // Two parts of the same five minutes, before and while it is written.
            _ => {
                store.pause();
                both(&mut pc, &mut store, 7, 1.);
                store.resume();
                both(&mut pc, &mut store, 7, cpu);
                file.save(&mut store, |store| {
                    store.pause();
                    store.resume();
                    both(&mut pc, store, 9, cpu);
                });
            }
        }
    }
    file.save(&mut store, |_| ());

    let all = range(START, START + 2000);
    let mut pauses = 0;
    for step_s in [10, 60, 300] {
        let expected = reference.parts(step_s, all);
        let rows = file.rows.range((step_s, 0)..(step_s + 1, 0));
        assert_eq!(rows.clone().count(), expected.len());
        for (expected, (_, row)) in expected.iter().zip(rows) {
            // The store had no data while it was paused.
            let paused = expected.cov_ms - row.cov_ms;
            pauses += paused;
            if paused == 0 {
                let cpu = |part: &Part| part.bucket().get(Metric::Cpu).unwrap();
                assert!((cpu(row) - cpu(expected)).abs() < 1e-5);
                assert_eq!(row.apps_cov_ms, expected.apps_cov_ms);
            }
        }
    }
    // Seven seconds each time, and one after each interruption, because a rate needs two readings.
    assert_eq!(pauses, 3 * 2 * 9_000);
    // The counters do not go on over a pause.
    let total = Part::add_up(file.days).remove(0);
    let seconds = reference.app_totals(all)[0].cpu_ms / 800;
    assert!((total.cpu_ms / 800).abs_diff(seconds - 2 * 7) <= 4);
    assert!(store.app_totals(all).is_empty());
    // The apps of every second are not in the file, so the hour stays in memory.
    assert!(store.parts(1, all).len() > 800);
    let is_finest = |part: &Part| part.step_s == 1;
    assert!(
        store
            .unsaved()
            .parts
            .iter()
            .filter(|part| is_finest(part))
            .count()
            < 60
    );
}

#[test]
fn what_is_deleted_while_it_is_written_does_not_come_back() {
    let mut pc = Pc::new(500, START);
    pc.apps = vec![Pc::load("secret.exe", 0.3), Pc::load("a.exe", 0.1)];
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 100);
    let always = range(i64::MIN, i64::MAX);

    let unsaved = store.unsaved();
    store.leave_out([AppKey::of_program(None, "secret.exe")].into());
    store.not_saved();
    assert!(!format!("{:?}", store.unsaved().days).contains("secret"));
    store.forget(always);
    store.not_saved();
    assert!(store.app_totals(always).is_empty());

    store.forget_all();
    record(&mut pc, &mut store, 100);
    // The file has the old part, which will be deleted, but not the new one.
    store.saved(&unsaved);
    let news = store.unsaved();
    let seconds = news.parts.iter().filter(|part| part.step_s == 1).count();
    assert!((99..=101).contains(&seconds), "{seconds}");
    let minutes = news.parts.iter().filter(|part| part.step_s == 60);
    assert!((99_000..=101_000).contains(&minutes.map(|part| part.cov_ms).sum::<u32>()));
}

#[test]
fn a_second_that_comes_again_is_saved_again() {
    let mut pc = Pc::new(500, START);
    pc.cpu = Some(0.2);
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 200);
    let unsaved = store.unsaved();
    store.saved(&unsaved);
    // The clock is set back, so the PC has the same time once more.
    pc.unix_ms -= 100_000;
    pc.cpu = Some(0.6);
    record(&mut pc, &mut store, 70);
    let is_both = |part: &&Part| {
        let cpu = part.bucket().get(Metric::Cpu);
        part.step_s == 1 && cpu.is_some_and(|cpu| (cpu - 0.4).abs() < 1e-5)
    };
    let news = store.unsaved().parts;
    assert_eq!(news.iter().filter(is_both).count(), 70);
}

#[test]
fn what_the_user_deletes_is_gone() {
    let mut pc = Pc::new(500, START);
    pc.apps = vec![Pc::load("secret.exe", 0.3), Pc::load("a.exe", 0.1)];
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 900);
    let now = START + 900;
    let always = range(i64::MIN, i64::MAX);

    store.leave_out([AppKey::of_program(None, "secret.exe")].into());
    record(&mut pc, &mut store, 10);
    assert!(!format!("{store:?}").contains("private text"));
    let names: Vec<_> = store
        .app_totals(always)
        .into_iter()
        .map(|total| total.name)
        .collect();
    assert_eq!(names, ["".into(), Arc::<str>::from("a.exe")]);
    for step_s in [1, 10, 60, 300] {
        assert!(!format!("{:?}", store.parts(step_s, always)).contains("secret"));
    }

    store.forget(range(now - 600, now + 60));
    assert_eq!(
        store.series(Metric::Cpu, range(now - 600, now), 10).points[5].1,
        None
    );
    assert_eq!(store.minutes(always).len(), 5);
    assert!(store.app_totals(always).is_empty());

    store.forget_all();
    assert!(store.minutes(always).is_empty() && store.runs(always).is_empty());
    // It goes on, and the list of the apps that are left out stays.
    record(&mut pc, &mut store, 120);
    assert!(store.minutes(always).len() >= 2);
    assert!(!format!("{:?}", store.parts(10, always)).contains("secret"));
}

#[test]
fn a_pause_records_nothing_at_all() {
    let mut pc = Pc::new(500, START);
    pc.cpu = Some(0.5);
    let mut store = start(&mut pc);
    record(&mut pc, &mut store, 120);
    store.pause();
    record(&mut pc, &mut store, 120);
    store.user_marked(Mono(pc.mono_ms), UserMark::StillSlow);
    assert_eq!(store.recorded_until(), Some(START + 120));
    store.resume();
    record(&mut pc, &mut store, 120);
    let all = range(START, START + 360);
    assert!(store.verdicts(all).is_empty());
    let gaps: Vec<_> = store
        .gaps(all)
        .iter()
        .map(|gap| (gap.range, gap.why.name()))
        .collect();
    assert_eq!(gaps, [(range(START + 121, START + 241), "paused")]);
    assert_eq!(store.minutes(all).len(), 4);
}
