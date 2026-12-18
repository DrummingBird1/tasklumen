//! The past has to agree with itself, with the story that follows it, and with the programs that
//! run there.

use super::*;
use crate::{
    history::{StoredVerdict, UserMark},
    model::EngineKind,
    rules::{Arg, ArgName, VariantId},
    sim::{
        Scenario,
        tests::meter::{Measured, Meter, START},
    },
};
use std::collections::{HashMap, HashSet};
use times::{HOUR, MINUTE};

const SEED: u64 = 7;

fn every_pc() -> [Pc; 7] {
    [
        Pc::laptop(),
        Pc::laptop().on_battery(0.4),
        Pc::desktop(),
        Pc::old(),
        Pc::virtual_machine(),
        Pc::workstation(),
        Pc::tablet(),
    ]
}

/// One step of a tier: the whole PC, and its biggest apps.
type Piece = (Bucket, Vec<AppMeans>);

fn pieces(past: &Invented, tier: usize) -> Vec<Piece> {
    let pieces = past.tier(tier).into_iter().map(|piece| match piece {
        Past::Bucket {
            step_s,
            bucket,
            apps,
        } => {
            assert_eq!(step_s, TIERS[tier].step_s);
            (bucket, apps)
        }
        other => panic!("{other:?}"),
    });
    pieces.collect()
}

fn verdicts(past: &Invented) -> Vec<StoredVerdict> {
    let verdicts = past.verdicts().into_iter().map(|piece| match piece {
        Past::Verdict(verdict) => verdict,
        other => panic!("{other:?}"),
    });
    verdicts.collect()
}

fn near(one: f64, other: f64, part: f64) -> bool {
    (one - other).abs() <= part * one.abs().max(other.abs()) + 1e-6
}

#[test]
fn every_piece_is_where_a_store_expects_it() {
    for pc in every_pc() {
        let past = Invented::new(&pc, SEED, START);
        for (place, tier) in TIERS.iter().enumerate() {
            let step = i64::from(tier.step_s);
            let mut before = START - i64::from(tier.kept_s) - 1;
            for (bucket, apps) in pieces(&past, place) {
                assert!(
                    bucket.t > before && bucket.t % step == 0,
                    "{} {before}",
                    bucket.t
                );
                before = bucket.t;
                let end = bucket.t + i64::from(bucket.cov_s);
                assert!(bucket.cov_s > 0 && bucket.cov_s <= tier.step_s && end <= START);
                assert!(
                    past.times
                        .run_at(range(bucket.t, bucket.t + step))
                        .is_some()
                );
                for (metric, value) in &bucket.values {
                    let most = match metric {
                        Metric::Cpu
                        | Metric::CpuLow
                        | Metric::CpuLimit
                        | Metric::Paging
                        | Metric::DiskBusy
                        | Metric::Gpu
                        | Metric::Resent => 1.0,
                        _ => f32::MAX,
                    };
                    assert!((0.0..=most).contains(value), "{metric:?} {value}");
                }
                let cpu = bucket.get(Metric::Cpu);
                assert!(cpu >= bucket.get(Metric::CpuLow), "{bucket:?}");
                let (others, own) = apps.split_last().expect("there is always somebody");
                assert!(own.len() <= tier.apps && others.kind == AppKind::Others);
                assert!(
                    own.iter()
                        .all(|app| app.kind != AppKind::Others && !app.name.is_empty())
                );
                let keys: HashSet<_> = apps.iter().map(|app| &app.key).collect();
                assert_eq!(keys.len(), apps.len());
            }
        }
    }
}

#[test]
fn the_finer_steps_add_up_to_the_coarser_ones() {
    for pc in [Pc::laptop(), Pc::old()] {
        let past = Invented::new(&pc, SEED, START);
        let tiers: Vec<Vec<Piece>> = (0..TIERS.len()).map(|tier| pieces(&past, tier)).collect();
        let mut compared = 0;
        for place in 1..TIERS.len() {
            let mut fine = tiers[place - 1].iter().peekable();
            let first = tiers[place - 1][0].0.t;
            let step = i64::from(TIERS[place].step_s);
            for (coarse, _) in tiers[place].iter().filter(|(bucket, _)| bucket.t >= first) {
                let mut cov_s = 0;
                let mut sums = [0.0; Metric::ALL.len()];
                while let Some((bucket, _)) = fine.next_if(|(fine, _)| fine.t < coarse.t + step) {
                    if bucket.t < coarse.t {
                        continue;
                    }
                    cov_s += bucket.cov_s;
                    for (metric, value) in &bucket.values {
                        sums[*metric as usize] += f64::from(*value) * f64::from(bucket.cov_s);
                    }
                }
                assert_eq!(cov_s, coarse.cov_s, "{}", coarse.t - START);
                // A step without any transfer has no latency.
                let values = coarse.values.iter();
                for (metric, value) in values.filter(|(one, _)| *one != Metric::DiskLatency) {
                    let mean = sums[*metric as usize] / f64::from(cov_s);
                    // Where a step would be busier than the whole processor, a little is cut off.
                    let same = near(mean, f64::from(*value), 0.02);
                    assert!(same, "{} {metric:?}: {mean} {value}", coarse.t - START);
                    compared += 1;
                }
            }
        }
        assert!(compared > 20_000, "{compared}");
    }
}

#[test]
fn a_day_is_the_sum_of_its_minutes() {
    let past = Invented::new(&Pc::laptop(), SEED, START);
    let mut minutes: BTreeMap<i64, (f64, f64, f64)> = BTreeMap::new();
    for (bucket, _) in pieces(&past, COARSEST) {
        let sum = minutes.entry(bucket.t.div_euclid(DAY) * DAY).or_default();
        let times = |metric| {
            f64::from(bucket.get(metric).expect("it is measured")) * f64::from(bucket.cov_s)
        };
        let share = times(Metric::Cpu) - DRIVERS * f64::from(bucket.cov_s);
        sum.0 += share * past.machine.processors * 1000.0;
        sum.1 += times(Metric::DiskRead) + times(Metric::DiskWrite);
        sum.2 += times(Metric::NetReceive) + times(Metric::NetSend);
    }
    let mut days: BTreeMap<i64, (f64, f64, Option<f64>)> = BTreeMap::new();
    for piece in past.days() {
        let Past::Day { start, total } = piece else {
            panic!("{piece:?}")
        };
        let sum = days.entry(start).or_default();
        sum.0 += total.cpu_ms as f64;
        sum.1 += total.io as f64;
        if let Some(net) = total.net {
            *sum.2.get_or_insert(0.0) += (net.rx + net.tx) as f64;
            assert!(net.cov_s <= total.cov_s);
        }
    }
    // The oldest day of the totals is whole, also where the buckets have already been dropped.
    let (first, _) = days.pop_first().expect("there are days");
    minutes.remove(&first);
    assert!(days.len() > 18 && days.keys().eq(minutes.keys()));
    let without_service = days.values().filter(|day| day.2.is_none()).count();
    assert!((5..18).contains(&without_service), "{without_service}");
    for (day, minutes) in days.values().zip(minutes.values()) {
        assert!(
            near(day.0, minutes.0, 0.01) && near(day.1, minutes.1, 0.01),
            "{day:?} {minutes:?}"
        );
    }
    let (last, minutes) = (days.values().last(), minutes.values().last());
    let (last, minutes) = last.zip(minutes).expect("there are days");
    assert!(near(
        last.2.expect("the service measures it"),
        minutes.2,
        0.01
    ));
}

#[test]
fn the_same_seed_gives_the_same_past() {
    let past = |seed| past(&Pc::old(), seed, START).collect::<Vec<Past>>();
    let one = past(1);
    assert!(one == past(1));
    assert!(one != past(2));
    // Each kind in one piece, and the buckets from the finest step to the coarsest.
    let place = |piece: &Past| match piece {
        Past::Run(_) => 0,
        Past::Verdict(_) => 1,
        Past::Day { .. } => 2,
        Past::Bucket { step_s, .. } => 2 + step_s,
    };
    assert!(one.is_sorted_by_key(place));
}

#[test]
fn the_apps_and_the_others_are_the_whole() {
    let past = Invented::new(&Pc::desktop(), SEED, START);
    for tier in 0..TIERS.len() {
        for (bucket, apps) in pieces(&past, tier) {
            let sum = |what: Resource| -> Option<f64> {
                let of = |app: &AppMeans| {
                    let mut values = app.values.iter();
                    values
                        .find(|(other, _)| *other == what)
                        .map(|(_, value)| f64::from(*value))
                };
                apps.iter().map(of).sum()
            };
            let pc = |metric| f64::from(bucket.get(metric).expect("it is measured"));
            let cpu = sum(Resource::Cpu).expect("it is measured") + DRIVERS;
            assert!(near(cpu, pc(Metric::Cpu), 0.001), "{cpu} {bucket:?}");
            let io = pc(Metric::DiskRead) + pc(Metric::DiskWrite);
            assert!(near(sum(Resource::Io).expect("it is measured"), io, 0.001));
            let memory = sum(Resource::Memory).expect("it is measured");
            let all = past.machine.taken + memory + pc(Metric::MemAvailable);
            assert!(near(all, past.machine.installed, 0.001), "{all} {bucket:?}");
            assert_eq!(
                sum(Resource::Gpu).is_some(),
                bucket.get(Metric::Gpu).is_some()
            );
            if let Some(net) = sum(Resource::Net) {
                let all = pc(Metric::NetReceive) + pc(Metric::NetSend);
                assert!(near(net, all, 0.001), "{net} {all}");
            }
        }
    }
}

#[test]
fn it_has_every_kind_of_gap() {
    let past = Invented::new(&Pc::laptop(), SEED, START);
    let runs = &past.times.runs;
    assert!(
        runs.windows(2)
            .any(|pair| pair[1].start - pair[0].end > DAY)
    );
    assert!(runs.windows(2).all(|pair| pair[1].start > pair[0].end));
    let holes: Vec<i64> = past
        .times
        .measured
        .windows(2)
        .filter(|pair| past.times.run_at(pair[0]) == past.times.run_at(pair[1]))
        .map(|pair| pair[1].start - pair[0].end)
        .collect();
    let has = |from: i64, to: i64| holes.iter().any(|hole| (from..to).contains(hole));
    assert!(has(5 * HOUR, 15 * HOUR), "no night of sleep: {holes:?}");
    assert!(has(20 * MINUTE, 75 * MINUTE), "no break: {holes:?}");
    assert!(has(2 * HOUR, 130 * MINUTE), "no paused history: {holes:?}");
    // Somebody who looks at the last hour sees one too.
    let last = past.times.covered(range(START - HOUR, START));
    assert!((HOUR - 10 * MINUTE..HOUR).contains(&last), "{last}");

    let buckets = pieces(&past, COARSEST);
    for metric in [Metric::Gpu, Metric::DiskBusy] {
        let without = buckets
            .iter()
            .filter(|(bucket, _)| bucket.get(metric).is_none());
        let without: Vec<i64> = without.map(|(bucket, _)| bucket.t).collect();
        let hours = without.len() as i64 * BLOCK / HOUR;
        assert!((3..40).contains(&hours), "{metric:?} {hours}");
        assert!(buckets[0].0.t < without[0] && without[without.len() - 1] < START - DAY);
    }
    let traffic = |apps: &[AppMeans]| {
        let mut values = apps[0].values.iter();
        values.any(|(what, _)| *what == Resource::Net)
    };
    let first = buckets
        .iter()
        .position(|(_, apps)| traffic(apps))
        .expect("it is measured");
    assert!(first > 0 && buckets[first..].iter().all(|(_, apps)| traffic(apps)));
    let partly = |(bucket, _): &&Piece| i64::from(bucket.cov_s) < BLOCK;
    assert!(buckets.iter().filter(partly).count() > 20);
}

#[test]
fn what_was_found_fits_to_its_sentence() {
    // Also late in the evening, early in the morning and on a Sunday.
    let starts = [
        START,
        START + 9 * HOUR,
        START + 18 * HOUR,
        START + 70 * HOUR,
    ];
    let seeds = (0..6).flat_map(|seed| starts.map(|start| (seed, start)));
    let all = seeds.flat_map(|(seed, start)| every_pc().map(|pc| (pc, seed, start)));
    for (pc, seed, start) in all {
        let past = Invented::new(&pc, seed, start);
        let found = verdicts(&past);
        assert!(found.len() >= 9, "{seed} {} {found:?}", start - START);
        assert!(found.is_sorted_by_key(|verdict| verdict.t_start));
        for verdict in &found {
            let mut names: HashSet<ArgName> = verdict.args.iter().map(|(name, _)| name).collect();
            assert!(!names.contains(&ArgName::App));
            if verdict.app.is_some() {
                names.insert(ArgName::App);
            }
            let wanted: HashSet<ArgName> = verdict.variant.args().iter().copied().collect();
            assert_eq!(names, wanted, "{verdict:?}");
            assert_eq!(verdict.rule, verdict.variant.rule());
            let place = past
                .times
                .run_at(range(verdict.t_start, verdict.t_start + 1));
            let run = past.times.runs[place.expect("the program ran")];
            assert!(
                verdict
                    .t_end
                    .is_none_or(|end| verdict.t_start <= end && end <= run.end)
            );
        }
        let marked = |mark| {
            found
                .iter()
                .filter(|verdict| verdict.user == Some(mark))
                .count()
        };
        assert_eq!(
            (marked(UserMark::ActionUsed), marked(UserMark::StillSlow)),
            (1, 1)
        );
        let cut_off = found
            .iter()
            .filter(|verdict| verdict.t_end.is_none())
            .count();
        assert_eq!(cut_off, 1);
        let recent = found
            .iter()
            .filter(|verdict| verdict.t_start > start - HOUR)
            .count();
        assert_eq!(recent, 1, "{seed} {}", start - START);
    }
}

#[test]
fn a_sentence_says_what_the_charts_show() {
    let past = Invented::new(&Pc::laptop().on_battery(0.4), SEED, START);
    let tiers: Vec<Vec<Piece>> = (0..TIERS.len()).map(|tier| pieces(&past, tier)).collect();
    let mut compared = HashSet::new();
    for verdict in verdicts(&past) {
        let Some(end) = verdict.t_end else { continue };
        for (tier, pieces) in tiers.iter().enumerate() {
            let step = i64::from(TIERS[tier].step_s);
            let inside = |(bucket, _): &&Piece| {
                verdict.t_start <= bucket.t
                    && bucket.t + step <= end
                    && i64::from(bucket.cov_s) == step
            };
            for (bucket, apps) in pieces.iter().filter(inside) {
                let pc = |metric| f64::from(bucket.get(metric).expect("it is measured"));
                let app = |what: Resource| {
                    let (key, _) = verdict.app.as_ref().expect("the sentence names it");
                    let app = apps
                        .iter()
                        .find(|app| app.key == *key)
                        .expect("it is at the top");
                    let mut values = app.values.iter();
                    let value = values.find(|(other, _)| *other == what);
                    f64::from(value.expect("it is measured").1)
                };
                let shown = match verdict.variant {
                    VariantId::CpuNamed => vec![
                        (ArgName::Pct, pc(Metric::Cpu)),
                        (ArgName::Share, app(Resource::Cpu)),
                    ],

                    VariantId::MemLowNamed => vec![
                        (ArgName::Free, pc(Metric::MemAvailable)),
                        (ArgName::Size, app(Resource::Memory)),
                    ],
                    VariantId::ThrottlePower => vec![(ArgName::Pct, pc(Metric::CpuLimit))],
                    VariantId::NetOffline => {
                        assert_eq!(pc(Metric::NetReceive), 0.0);
                        assert_eq!(bucket.get(Metric::Resent), None);
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
                for (name, shown) in shown {
                    let said = match verdict.args.get(name) {
                        Some(Arg::Share(share)) => f64::from(share.get()),
                        Some(Arg::Bytes(bytes)) => *bytes as f64,
                        other => panic!("{other:?}"),
                    };
                    // The mood of a single second can be different.
                    assert!(
                        near(said, shown, 0.2),
                        "{:?} {name:?}: {said} {shown}",
                        verdict.variant
                    );
                    compared.insert((verdict.variant, name));
                }
            }
        }
    }
    assert_eq!(compared.len(), 5, "{compared:?}");
}

/// What a played PC did on average in the first hour of a story without any event.
fn an_hour(pc: Pc) -> (Meter, Vec<Measured>) {
    let mut meter = Meter::new(&Scenario::on(pc, "a usual hour"), SEED);
    let hour = meter.run(3600);
    (meter, hour)
}

#[test]
fn on_average_everybody_does_what_a_played_hour_shows() {
    for pc in [Pc::laptop(), Pc::desktop(), Pc::old()] {
        let (meter, hour) = an_hour(pc);
        let world = meter.world();
        let seconds = hour.len() as f64;
        let mut played: HashMap<_, (f64, f64, f64)> = HashMap::new();
        for (id, used) in hour.iter().flat_map(|second| &second.processes) {
            let sum = played.entry(*id).or_default();
            sum.0 += used.processor / seconds;
            sum.1 += used.disk / seconds;
            sum.2 += used.network / seconds;
        }
        let day = |windows| {
            let times = (0..3600).map(|second| day_of(windows, START + second));
            times.sum::<f64>() / 3600.0
        };
        let days = (day(false), day(true));
        let (mut load, mut disk, mut net, mut gpu) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 0.0);
        for (process, average) in world.processes.iter().zip(world.averages()) {
            let app = world.units[process.unit].app.is_some();
            let day = if app { days.0 } else { days.1 };
            let played = played.get(&process.id).copied().unwrap_or_default();
            load.0 += played.0;
            load.1 += average.load * day / f64::from(world.pc.logical);
            disk.0 += played.1;
            disk.1 += average.disk * day;
            net.0 += played.2;
            net.1 += average.network * day;
            gpu += average.graphics * day;
        }
        let engines = hour.iter().flat_map(|second| &second.engines);
        let engines = engines.filter(|(_, kind, _)| *kind == EngineKind::Graphics);
        let shown = engines.map(|(_, _, load)| load / seconds).sum::<f64>();
        let same = near(load.0, load.1, 0.1) && near(disk.0, disk.1, 0.1);
        assert!(
            same && near(gpu, shown, 0.1),
            "{load:?} {disk:?} {gpu} {shown}"
        );
        // Without the service nobody knows which app uses the network.
        assert!(!world.pc.service || near(net.0, net.1, 0.1), "{net:?}");
    }
}

#[test]
fn the_story_goes_on_where_the_past_ends() {
    for pc in [Pc::laptop(), Pc::desktop(), Pc::old(), Pc::tablet()] {
        let past = Invented::new(&pc, SEED, START);
        let (meter, hour) = an_hour(pc);
        // Without the minutes in which something special happened.
        let quiet = |(bucket, _): &&Piece| {
            let time = range(bucket.t, bucket.t + BLOCK);
            bucket.t > START - 2 * HOUR
                && past.events.iter().all(|one| overlap(one.time, time) == 0)
        };
        let before = pieces(&past, COARSEST);
        let before: Vec<&Piece> = before.iter().filter(quiet).collect();
        let get = |(bucket, _): &Piece, metric| f64::from(bucket.get(metric).expect("it is there"));
        let loads = before.iter().map(|piece| get(piece, Metric::Cpu));
        let load = loads.sum::<f64>() / before.len() as f64;
        let played = hour.iter().map(|second| second.load).sum::<f64>() / hour.len() as f64;
        assert!(near(load, played, 0.35), "{load} {played}");
        // Some of the apps have been opened only lately.
        let available = get(before[before.len() - 1], Metric::MemAvailable);
        let played = hour[0].available as f64;
        let installed = meter.world().pc.memory as f64;
        assert!(
            (available - played).abs() < 0.02 * installed,
            "{available} {played}"
        );
    }
}
