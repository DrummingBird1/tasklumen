//! Whole snapshots: what comes out when the sources answer early, late, wrong or not at all.

mod desk;
mod noise;
mod world;

use super::*;
use crate::model::{
    Ticks,
    raw::{RawCpu, RawLp, RawProc, RawProcs},
};
use noise::Noise;
use proptest::{collection::vec, prelude::*};
use world::{BUSY, Life, Step, World};

pub(crate) use super::processes::tests::{identity, row};

/// A case that fails is printed. It belongs into a test of its own and not into a file.
fn cases(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..Default::default()
    }
}

/// Processes with eight numbers. Some run all the time, and others pass their number on and on.
fn lives() -> impl Strategy<Value = Vec<Life>> {
    let work = || (1..=BUSY / 8, 1_u64..5000, 0_u32..=8);
    let short = vec((1_u64..15_000, 1_u64..15_000, work()), 1..15);
    let number = prop_oneof![
        work().prop_map(|work| vec![(0, 1 << 40, work)]),
        short.prop_map(|lives| {
            let mut now = 90_000;
            let life = |(gap, length, work)| {
                let start = now + gap;
                now = start + length;
                (start, now, work)
            };
            lives.into_iter().map(life).collect::<Vec<_>>()
        }),
    ];
    vec(number, 1..=8).prop_map(|numbers| {
        let mut all = Vec::new();
        for (number, lives) in (1..).zip(numbers) {
            all.extend(lives.into_iter().map(|(start, end, work)| Life {
                pid: number * 4,
                parent: work.2 * 4,
                start,
                end,
                work: work.0,
                bytes: work.1,
            }));
        }
        all
    })
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let wait = prop_oneof![3 => 900_u64..1100, 2 => 1_u64..400, 1 => 1000_u64..10_000];
    let sleep = prop::option::weighted(0.05, 1_u64..10);
    let step = (wait, sleep, any::<[u32; 5]>(), any::<u64>());
    let step = step.prop_map(|(wait, sleep, bits, delays)| Step {
        wait,
        sleep,
        // Each source is left out in one of four steps and fails in one of eight.
        reads: bits[0] | bits[1],
        fails: bits[2] & bits[3] & bits[4],
        delays,
    });
    vec(step, 1..40)
}

/// One call of the deriver: what went in, and what came out.
struct Call<'a> {
    has_slept: bool,
    raw: RawTick,
    table: &'a Timetable,
    snapshot: Snapshot,
}

fn play(world: &mut World, steps: &[Step], mut look: impl FnMut(&mut World, Call<'_>)) {
    let mut deriver = Deriver::new(World::facts());
    let mut table = World::table();
    for step in steps {
        if let Some(hours) = step.sleep {
            deriver.slept();
            table.slept(world.slept(hours));
        }
        let raw = world.read(*step);
        let call = Call {
            has_slept: step.sleep.is_some(),
            snapshot: deriver.tick(world.now(), &raw, &table),
            raw,
            table: &table,
        };
        look(world, call);
    }
}

/// What is true for every snapshot, whatever was read.
fn hold_together(snapshot: &Snapshot) {
    // This text has all numbers in it, also those that somebody adds to a snapshot later.
    let text = format!("{snapshot:?}");
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || "+-.".contains(letter);
    for word in text.split(|letter| !is_letter(letter)) {
        let is_whole = word.parse::<i64>().is_ok();
        if let Ok(number) = word.parse::<f64>() {
            let is_right = is_whole || (number.is_finite() && number >= 0.);
            assert!(is_right, "{word} in {text}");
        }
    }
    let Some(procs) = snapshot.procs.get() else {
        return;
    };
    let shares = procs.rows.iter().filter_map(|row| row.cpu.into_value());
    let sum: f64 = shares.map(|cpu| f64::from(cpu.get())).sum();
    assert!(sum < 1.0001, "{sum}");
    let apps = snapshot.apps.get().unwrap();
    let is_in = |id: ProcId, group| apps.group(group).unwrap().members.contains(&id);
    for row in &procs.rows {
        assert!(is_in(row.id, row.group));
        assert!(row.parent.is_none_or(|parent| procs.get(parent).is_some()));
    }
    let members: usize = apps.iter().map(|app| app.members.len()).sum();
    assert_eq!(members, procs.rows.len());
    for app in apps.iter() {
        assert_eq!(app.lead, app.members[0]);
    }
    if let Some(windows) = snapshot.windows.get() {
        assert!(windows.hung.iter().all(|hung| is_in(hung.id, hung.group)));
        assert!(windows.tops.iter().all(|top| procs.get(top.id).is_some()));
        assert!(
            windows
                .focus
                .is_none_or(|focus| is_in(focus.proc, focus.group))
        );
    }
}

proptest! {
    #![proptest_config(cases(300))]

    #[test]
    fn what_is_shown_is_true(lives in lives(), steps in steps()) {
        play(&mut World::new(lives), &steps, |world, call| {
            hold_together(&call.snapshot);
            world.check(&call.snapshot);
        });
    }

    #[test]
    fn the_order_of_a_list_means_nothing(lives in lives(), steps in steps(), by in 0_usize..9) {
        let mut other = Deriver::new(World::facts());
        play(&mut World::new(lives), &steps, |world, call| {
            if call.has_slept {
                other.slept();
            }
            let turned = turned(call.raw, by);
            assert_eq!(other.tick(world.now(), &turned, call.table), call.snapshot);
        });
    }

    #[test]
    fn the_processes_and_the_rest_are_the_total(
        steps in vec((900_u64..5000, prop::array::uniform6(0_u64..1000)), 2..10),
    ) {
        let mut deriver = Deriver::new(World::facts());
        let mut now = 0;
        // Four processes, the work of nobody, and the time without work.
        let mut spent = [0; 6];
        for (count, (wall, parts)) in steps.into_iter().enumerate() {
            now += wall;
            let whole = 2 * wall * 10_000;
            let all = parts.iter().sum::<u64>().max(1);
            let mut new = parts.map(|part| whole * part / all);
            new[5] = whole - new[..5].iter().sum::<u64>();
            for (spent, new) in spent.iter_mut().zip(new) {
                *spent += new;
            }
            let snapshot = deriver.tick(Mono(now), &two_processors(now, spent), &World::table());
            if count == 0 {
                continue;
            }
            let share = |ticks: u64| ticks as f64 / whole as f64;
            let procs = snapshot.procs.get().unwrap();
            let shares = procs.rows.iter().map(|row| row.cpu.into_value().unwrap());
            let shares: Vec<_> = shares.map(|share| f64::from(share.get())).collect();
            for (shown, new) in shares.iter().zip(new) {
                prop_assert!((shown - share(new)).abs() < 1e-6, "{shown} of {new}");
            }
            let total = snapshot.cpu.get().unwrap().total.into_value().unwrap();
            let rest = f64::from(total.get()) - shares.iter().sum::<f64>();
            prop_assert!((rest - share(new[4])).abs() < 1e-6, "{rest} of {}", new[4]);
        }
    }
}

proptest! {
    #![proptest_config(cases(500))]

    #[test]
    fn no_number_is_too_wrong(
        numbers in vec(prop_oneof![Just(0), Just(u64::MAX), 1_u64..100, any::<u64>()], 0..3000),
    ) {
        let mut noise = Noise::new(numbers);
        let mut deriver = Deriver::new(World::facts());
        let mut now = 0_u64;
        for _ in 0..6 {
            now = now.saturating_add(match noise.number() % 4 {
                0 => noise.number(),
                _ => 1000,
            });
            if noise.number() % 8 == 7 {
                deriver.slept();
            }
            let raw = noise.tick(now);
            hold_together(&deriver.tick(Mono(now), &raw, &World::table()));
        }
    }
}

/// The same tick with every list in another order. Only of the windows does the order say
/// something.
fn turned(mut raw: RawTick, by: usize) -> RawTick {
    fn turn<T>(list: &mut [T], by: usize) {
        list.reverse();
        let length = list.len().max(1);
        list.rotate_left(by % length);
    }
    macro_rules! turn {
        ($($field:ident)*) => {
            $(if let Some(Reading { data: Ok(list), .. }) = &mut raw.$field {
                turn(list, by);
            })*
        };
    }
    turn! { disk_list volumes space nics gpus gpu_procs gpu_proc_mem services ports }
    turn(&mut raw.disks, by);
    turn(&mut raw.identities, by);
    if let Some(Reading {
        data: Ok(procs), ..
    }) = &mut raw.procs
    {
        turn(&mut Arc::make_mut(procs).rows, by);
    }
    if let Some(Reading {
        data: Ok(extra), ..
    }) = &mut raw.extra
    {
        turn(&mut extra.procs, by);
    }
    if let Some(Reading {
        data: Ok(windows), ..
    }) = &mut raw.windows
    {
        turn(&mut windows.hung, by);
    }
    raw
}

/// What two processors spent on four processes, on others and on nothing.
fn two_processors(now: u64, spent: [u64; 6]) -> RawTick {
    let processor = |idle| RawLp {
        idle: Ticks(idle),
        kernel: Ticks(idle),
        user: Ticks(now * 10_000 - idle),
        ..Default::default()
    };
    let idle = spent[5] / 2;
    let cpu = RawCpu {
        per_lp: vec![processor(idle), processor(spent[5] - idle)],
    };
    let rows = (1..).zip(&spent[..4]).map(|(pid, spent)| RawProc {
        user: Ticks(*spent),
        ..processes::tests::raw_proc(ProcId { pid, start: 0 })
    });
    let procs = RawProcs {
        rows: rows.collect(),
        ..Default::default()
    };
    let at = Mono(now);
    RawTick {
        filetime: now * 10_000,
        cpu: Some(Reading { at, data: Ok(cpu) }),
        procs: Some(Reading {
            at,
            data: Ok(Arc::new(procs)),
        }),
        ..Default::default()
    }
}

/// Three processes that run all the time. The second one is the parent of the third.
fn constant() -> World {
    let life = |pid, parent| Life {
        pid,
        parent,
        start: 0,
        end: u64::MAX / 2,
        work: BUSY / 4,
        bytes: 100,
    };
    World::new(vec![life(4, 0), life(8, 0), life(12, 8)])
}

#[test]
fn with_every_source_in_time_nothing_is_missing() {
    let mut counts = Vec::new();
    play(&mut constant(), &[Step::PUNCTUAL; 4], |world, call| {
        world.check(&call.snapshot);
        counts.push((world.right, world.missing));
    });
    // The first readings have nothing to be compared with. After that, everything is there.
    let missing: Vec<_> = counts.iter().map(|(_, missing)| *missing).collect();
    assert!(missing[0] > 0);
    assert_eq!(missing[1..], [missing[0]; 3]);
    let right = |place: usize| counts[place].0 - counts[place - 1].0;
    assert!(right(1) > 60, "{}", right(1));
    assert_eq!([right(2), right(3)], [right(1); 2]);
}

#[test]
fn snapshots_share_what_has_not_changed() {
    let nothing_read = Step {
        wait: 500,
        reads: 0,
        ..Step::PUNCTUAL
    };
    let steps = [Step::PUNCTUAL, Step::PUNCTUAL, Step::PUNCTUAL, nothing_read];
    let mut snapshots = Vec::new();
    play(&mut constant(), &steps, |_, call| {
        snapshots.push(call.snapshot)
    });
    let [_, before, same, none] = &snapshots[..] else {
        unreachable!()
    };
    macro_rules! is_shared {
        ($one:ident $other:ident: $($part:ident)*) => {
            $({
                let parts = [$one, $other].map(|snapshot| snapshot.$part.data.value().unwrap());
                assert!(Arc::ptr_eq(parts[0], parts[1]), stringify!($part));
            })*
        };
    }
    is_shared! { same none: cpu mem disks vols nics net gpus procs apps services windows }
    // These were read again, and they are as before.
    is_shared! { before same: vols nics net services }
    let names = [before, same].map(|snapshot| &snapshot.procs.get().unwrap().rows[0].name);
    assert!(Arc::ptr_eq(names[0], names[1]));
}

#[test]
fn before_the_first_reading_everything_says_why_it_is_missing() {
    /// The calendar clock one second after the start of 1970.
    const FILETIME: u64 = 116_444_736_010_000_000;
    let raw = RawTick {
        filetime: FILETIME,
        ..Default::default()
    };
    let table = Timetable::at_start(Mono(5000));
    let snapshot = Deriver::new(World::facts()).tick(Mono(5000), &raw, &table);
    assert_eq!(snapshot, Snapshot::empty(1, Mono(5000), 1, NOT_YET));
}
