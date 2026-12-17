use super::{
    columns::{AppColumn, Column, Join},
    part::Part,
    testing::{Load, Pc},
    *,
};
use crate::model::{Sig, Why};

const START: i64 = 1_800_000_000;

/// Records until every bucket is over.
fn finish(pc: &mut Pc, sampler: &mut Downsampler) -> Vec<Part> {
    pc.mono_ms += 600_000;
    pc.unix_ms += 600_000;
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    sampler.by_ref().collect()
}

fn of_tier(parts: &[Part], step_s: u32) -> Vec<&Part> {
    let parts = parts.iter().filter(|part| part.step_s == step_s);
    parts.collect()
}

/// The value of a bucket, calculated from its seconds without the help of the downsampler.
fn from_seconds(seconds: &[&Part], column: Column) -> Option<f32> {
    let values = seconds.iter().filter_map(|part| {
        let weight = match column.join() {
            Join::PerTransfer => part.get(Column::DiskOps)?,
            _ => 1.,
        };
        Some((f64::from(part.get(column)?), f64::from(weight)))
    });
    let values: Vec<_> = values.collect();
    let only = || values.iter().map(|(value, _)| *value);
    let value = match column.join() {
        Join::Mean | Join::PerTransfer => {
            let sum: f64 = values.iter().map(|(value, weight)| value * weight).sum();
            let weight: f64 = values.iter().map(|(_, weight)| weight).sum();
            (weight > 0.).then_some(sum / weight)
        }
        Join::Highest => only().reduce(f64::max),
        Join::Newest => only().next_back(),
        Join::Total => (!values.is_empty()).then(|| only().sum()),
    };
    value.map(|value| value as f32)
}

fn assert_near(column: Column, one: Option<f32>, other: Option<f32>) {
    let numbers = [one, other].map(|value| value.map(|value| column.to_number(value)));
    let is_same = match numbers {
        [Some(one), Some(other)] => one.abs_diff(other) <= 1,
        [one, other] => one == other,
    };
    assert!(is_same, "{column:?}: {numbers:?}");
}

fn assert_same(one: &Part, other: &Part) {
    for column in Column::ALL {
        assert_near(*column, one.get(*column), other.get(*column));
    }
}

/// Numbers that look random and are the same in every run.
fn noise(seed: u64) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 40) as f32 / (1 << 24) as f32
    }
}

#[test]
fn every_tier_says_what_the_seconds_say() {
    let mut pc = Pc::new(500, START + 7);
    let mut sampler = Downsampler::default();
    let mut random = noise(1);
    pc.apps = vec![Pc::load("a.exe", 0.1), Pc::load("b.exe", 0.2)];
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    for _ in 0..1500 {
        pc.cpu = Some(random());
        pc.low = (random() < 0.9).then(&mut random);
        pc.disk = (random(), random() * 50., (random() * 300.).floor());
        pc.received = random() * 1e7;
        pc.apps[0].cpu = random() / 2.;
        pc.apps[1].io = random() * 1e8;
        sampler.push(&Frame::from(&pc.after(1000)), &Verdict::checking());
    }
    let parts = finish(&mut pc, &mut sampler);
    let seconds = of_tier(&parts, 1);
    assert_eq!(seconds.len(), 1500);
    for step_s in [10, 60, 300] {
        let coarse = of_tier(&parts, step_s);
        let cov: u32 = coarse.iter().map(|part| part.cov_ms).sum();
        assert_eq!(cov, 1_500_000);
        for part in coarse {
            let inside = |second: &&&Part| part.time().contains(second.t);
            let inside: Vec<_> = seconds.iter().filter(inside).copied().collect();
            assert_eq!(part.cov_s() as usize, inside.len());
            assert_eq!(part.apps_cov_ms, part.cov_ms);
            for column in Column::ALL {
                assert_near(*column, part.get(*column), from_seconds(&inside, *column));
            }
            for app in ["a.exe", "b.exe"].map(|name| AppKey::of_program(None, name)) {
                let used = |part: &Part, column| part.row(&app).unwrap().get(column).unwrap();
                for column in [AppColumn::Cpu, AppColumn::Io, AppColumn::Memory] {
                    let sum: f32 = inside.iter().map(|second| used(second, column)).sum();
                    let (mean, value) = (sum / inside.len() as f32, used(part, column));
                    assert!((mean - value).abs() <= mean * 1e-4, "{mean} {value}");
                }
                let highest = inside.iter().map(|second| used(second, AppColumn::Cpu));
                let highest = highest.reduce(f32::max);
                assert_eq!(Some(used(part, AppColumn::CpuMax)), highest);
            }
        }
    }
}

#[test]
fn readings_that_come_rarely_lose_nothing() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.sweep_ms = 10_000;
    pc.apps = vec![Pc::load("a.exe", 0.5)];
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(300, |frame, verdict| sampler.push(frame, verdict));
    let parts = finish(&mut pc, &mut sampler);
    let long = of_tier(&parts, 300);
    assert_eq!(long.len(), 1);
    assert_eq!((long[0].cov_s(), long[0].apps_cov_s()), (300, 300));
    // Also a bucket that is as long as the time between two lists has its apps.
    assert!(
        of_tier(&parts, 10)
            .iter()
            .all(|part| part.apps_cov_s() == 10)
    );
    let key = AppKey::of_program(None, "a.exe");
    for part in &parts {
        assert_eq!(
            part.row(&key).and_then(|row| row.get(AppColumn::Cpu)),
            Some(0.5)
        );
    }
}

#[test]
fn nothing_is_recorded_in_a_pause_or_while_the_pc_sleeps() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(100, |frame, verdict| sampler.push(frame, verdict));
    // The PC sleeps for ten minutes.
    pc.wait(600_000);
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(100, |frame, verdict| sampler.push(frame, verdict));
    sampler.pause();
    pc.wait(600_000);
    pc.record(100, |frame, verdict| sampler.push(frame, verdict));
    let parts = finish(&mut pc, &mut sampler);
    // The first frame after a pause says only where the time begins.
    let times = [(0, 100), (700, 800), (1401, 1500)];
    let seconds: Vec<i64> = of_tier(&parts, 1)
        .iter()
        .map(|part| part.t - START)
        .collect();
    let expected: Vec<i64> = times.iter().flat_map(|(from, to)| *from..*to).collect();
    assert_eq!(seconds, expected);
    for part in &parts {
        let (start, end) = (part.t - START, part.end() - START);
        assert!(times.iter().any(|(from, to)| start < *to && end > *from));
    }
    let stretches: Vec<_> = sampler.take_stretches().into_values().collect();
    let all = TimeRange {
        start: START,
        end: START + 1500,
    };
    let gaps = Downsampler::gaps(&stretches, all);
    let gaps: Vec<_> = gaps
        .iter()
        .map(|gap| {
            (
                gap.range.start - START,
                gap.range.end - START,
                gap.why.name(),
            )
        })
        .collect();
    assert_eq!(gaps, [(101, 700, "asleep"), (801, 1401, "paused")]);
    assert_eq!(Downsampler::runs(&stretches, all), [all]);
}

#[test]
fn what_cannot_be_measured_is_missing_everywhere_and_never_zero() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.low = None;
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(300, |frame, verdict| sampler.push(frame, verdict));
    // The disk hangs: it is busy, and nothing completes.
    for second in 0..30 {
        pc.disk = (1., 1000. * second as f32, 0.);
        sampler.push(&Frame::from(&pc.after(1000)), &Verdict::checking());
    }
    let parts = finish(&mut pc, &mut sampler);
    for part in &parts {
        assert_eq!(part.get(Column::CpuLow), None);
        assert_eq!(part.get(Column::CpuLimit), None);
        assert_eq!(part.get(Column::DiskLatency), None);
        assert_eq!(part.get(Column::Cpu), Some(0.));
    }
    // The disk hangs from the first to the last second of these, and no mean hides it.
    let strain = |part: &Part| part.get(Column::DiskStrain).unwrap();
    assert!(
        of_tier(&parts, 10)[31..]
            .iter()
            .all(|part| strain(part) >= 1.)
    );
    assert_eq!(strain(of_tier(&parts, 10)[29]), 0.);
    let hangs = of_tier(&parts, 10).into_iter().skip(30);
    let highest: Vec<_> = hangs.map(|part| part.get(Column::DiskLatencyMax)).collect();
    assert_eq!(highest, [Some(9000.), Some(19_000.), Some(29_000.)]);
}

#[test]
fn two_parts_of_a_bucket_are_as_good_as_one() {
    let record = |from: i64, seconds, sampler: &mut Downsampler| {
        let mut pc = Pc::new(500, START + from);
        pc.apps = vec![Pc::load("a.exe", 0.4)];
        sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
        for second in from..from + seconds {
            pc.cpu = Some((second % 7) as f32 / 10.);
            // It runs only in the second half.
            if second == 150 {
                pc.apps.push(Pc::load("b.exe", 0.2));
            }
            sampler.push(&Frame::from(&pc.after(1000)), &Verdict::checking());
        }
        finish(&mut pc, sampler)
    };
    let whole = record(0, 300, &mut Downsampler::default());
    let first = record(0, 100, &mut Downsampler::default());
    let second = record(100, 200, &mut Downsampler::default());
    let long = |parts: &[Part]| of_tier(parts, 300)[0].clone();
    let both = long(&first).merge(&long(&second));
    let whole = long(&whole);
    assert_same(&both, &whole);
    assert_eq!(both.cov_ms, whole.cov_ms);
    let b = AppKey::of_program(None, "b.exe");
    let cpu = |part: &Part| part.row(&b).unwrap().get(AppColumn::Cpu).unwrap();
    assert!((cpu(&both) - 0.1).abs() < 1e-5 && (cpu(&whole) - 0.1).abs() < 1e-5);
}

#[test]
fn a_clock_that_is_set_back_gives_the_same_bucket_twice() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.cpu = Some(0.2);
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(300, |frame, verdict| sampler.push(frame, verdict));
    pc.unix_ms -= 300_000;
    pc.cpu = Some(0.6);
    pc.record(300, |frame, verdict| sampler.push(frame, verdict));
    let parts = finish(&mut pc, &mut sampler);
    let long: Vec<_> = of_tier(&parts, 300)
        .into_iter()
        .filter(|part| part.t == START)
        .collect();
    assert_eq!(long.len(), 2);
    let both = long[0].merge(long[1]);
    assert_eq!(both.cov_s(), 300);
    assert!((both.get(Column::Cpu).unwrap() - 0.4).abs() < 0.01);
    let stretches: Vec<_> = sampler.take_stretches().into_values().collect();
    assert_eq!(stretches[1].began, Began::ClockSet);
}

#[test]
fn an_app_with_two_groups_has_one_row() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.apps = vec![Pc::load("host.exe", 0.1), Pc::load("host.exe", 0.2)];
    let mut first = pc.first();
    // Only the name of its file is known, so it could be another one.
    let mut groups = first.apps.get().unwrap().to_vec();
    groups[1].provisional = true;
    first.apps = crate::model::Sec::new(first.at, groups.into());
    sampler.push(&Frame::from(&first), &Verdict::checking());
    pc.record(60, |frame, verdict| sampler.push(frame, verdict));
    let parts = finish(&mut pc, &mut sampler);
    for part in of_tier(&parts, 60) {
        assert_eq!(part.apps.len(), 2);
        let host = part.row(&AppKey::of_program(None, "host.exe")).unwrap();
        assert!((host.get(AppColumn::Cpu).unwrap() - 0.3).abs() < 1e-6);
    }
}

#[test]
fn days_count_what_windows_counted() {
    let day = days::DAY;
    let midnight = START.div_euclid(day) * day + day;
    let mut pc = Pc::new(500, midnight - 100);
    let mut sampler = Downsampler::default();
    pc.apps = vec![Load {
        io: 1_048_576.,
        net: 2048.,
        ..Pc::load("a.exe", 0.25)
    }];
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(100, |frame, verdict| sampler.push(frame, verdict));
    pc.metered = true;
    pc.record(200, |frame, verdict| sampler.push(frame, verdict));
    let days: Vec<_> = sampler.take_days();
    let days: Vec<_> = days
        .into_iter()
        .filter(|(_, total)| total.name.as_ref() == "a.exe")
        .collect();
    let [(first, before), (second, after)] = days.as_slice() else {
        panic!("{days:?}");
    };
    assert_eq!((*first, *second), (midnight - day, midnight));
    // A quarter of four processors is one second in each second. The reading at midnight belongs to
    // the new day.
    assert_eq!((before.cov_s, after.cov_s), (100, 200));
    assert_eq!((before.cpu_ms, after.cpu_ms), (99_000, 201_000));
    assert_eq!(after.io, 201 * 1_048_576);
    let net = after.net.unwrap();
    assert_eq!(
        (net.cov_s, net.rx, net.metered),
        (200, 200 * 2048, 200 * 2048)
    );
    assert_eq!(before.net.unwrap().metered, 0);
    assert_eq!(
        sampler
            .take_days()
            .iter()
            .map(|(_, total)| total.cpu_ms)
            .sum::<u64>(),
        0
    );
}

#[test]
fn an_app_that_is_left_out_is_only_in_the_sum_of_the_others() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.apps = vec![Pc::load("secret.exe", 0.5), Pc::load("a.exe", 0.1)];
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(50, |frame, verdict| sampler.push(frame, verdict));
    let secret = AppKey::of_program(None, "secret.exe");
    sampler.leave_out([secret.clone()].into());
    pc.record(50, |frame, verdict| sampler.push(frame, verdict));
    let mut parts: Vec<_> = sampler.open(None).collect();
    parts.extend(finish(&mut pc, &mut sampler));
    assert!(parts.len() > 100);
    for part in parts {
        assert_eq!(part.row(&secret), None);
        let others = part.others().unwrap().get(AppColumn::Cpu).unwrap();
        assert!((others - 0.5).abs() < 1e-6);
    }
    let days = sampler.take_days();
    assert!(days.iter().all(|(_, total)| total.key != secret));
    let others = days
        .iter()
        .find(|(_, total)| total.kind == crate::model::AppKind::Others);
    assert_eq!(others.unwrap().1.cpu_ms, 200_000);
}

#[test]
fn a_bucket_that_is_not_over_can_be_seen() {
    let mut pc = Pc::new(500, START);
    let mut sampler = Downsampler::default();
    pc.cpu = Some(0.5);
    sampler.push(&Frame::from(&pc.first()), &Verdict::checking());
    pc.record(70, |frame, verdict| sampler.push(frame, verdict));
    let open: Vec<_> = sampler.open(Some(60)).collect();
    let spans: Vec<_> = open
        .iter()
        .map(|part| (part.t - START, part.cov_s()))
        .collect();
    assert_eq!(spans, [(0, 60), (60, 10)]);
    assert_eq!(sampler.until(), Some(START + 70));
    // A source that never had a rate gives no time either.
    let mut blind = Downsampler::default();
    let mut snapshot = pc.after(1000);
    snapshot.cpu = crate::model::Sec::missing(snapshot.at, Why::SourceFailed);
    blind.push(&Frame::from(&snapshot), &Verdict::checking());
    assert_eq!(
        snapshot.cpu.read(|cpu| cpu.total),
        Sig::Unavailable(Why::SourceFailed)
    );
    assert_eq!(blind.open(None).count(), 0);
}
