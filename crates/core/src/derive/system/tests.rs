//! Processor, memory, power and heat on their own, without a list of processes.

use super::*;
use crate::model::{
    DeciC, Pace, Timetable,
    raw::{New, Reading},
};
use std::time::Duration;

/// One hundredth of a second in the unit of [`Ticks`].
const PERCENT: u64 = 100_000;
const FAILED: Why = Why::SourceFailed;

fn new<T>(second: u64, data: Result<T, Why>) -> New<T> {
    Some(Reading {
        at: Mono(second * 1000),
        data,
    })
}

/// Takes in what came at this second, and shows the processor and the memory.
fn take(system: &mut System, second: u64, raw: &RawTick) -> (Sec<CpuSample>, Sec<MemSample>) {
    let mut table = Timetable::idle(Mono(0));
    for row in [Row::Fast, Row::Limit, Row::PagePdh, Row::Minute] {
        table.set(Mono(0), row, Pace::Every(Duration::from_secs(1)));
    }
    let moment = Moment {
        now: Mono(second * 1000),
        filetime: 0,
        table: &table,
    };
    system.take(raw);
    let nobody = Processes::new();
    (system.cpu(moment, &nobody), system.mem(moment, &nobody))
}

/// A processor that does the same in every second, in percent: the work of programs, that of
/// Windows, and how much of the latter are interrupts.
fn lp(second: u64, [user, kernel, interrupts]: [u64; 3]) -> RawLp {
    let ticks = |percent: u64| Ticks(percent * PERCENT * second);
    RawLp {
        idle: ticks(100 - user - kernel),
        kernel: ticks(100 - user),
        user: ticks(user),
        dpc: ticks(interrupts / 2),
        interrupt: ticks(interrupts - interrupts / 2),
    }
}

fn cpu(system: &mut System, second: u64, per_lp: Vec<RawLp>) -> Sec<CpuSample> {
    let raw = RawTick {
        cpu: new(second, Ok(RawCpu { per_lp })),
        ..Default::default()
    };
    take(system, second, &raw).0
}

#[test]
fn every_processor_counts_alone_and_all_count_together() {
    let mut system = System::new();
    let read = |second| vec![lp(second, [60, 40, 20]), lp(second, [0, 0, 0])];
    let first = cpu(&mut system, 1, read(1));
    assert_eq!(first.get().unwrap().total, Sig::Unavailable(NOT_YET));
    let second = cpu(&mut system, 2, read(2));
    let sample = second.get().unwrap();
    let shares = [
        sample.total,
        sample.kernel,
        sample.interrupts,
        sample.interrupts_lp,
    ];
    assert_eq!(
        shares,
        [50., 20., 10., 20.].map(|percent| Ratio::of(percent, 100.))
    );
    assert_eq!(sample.per_lp, Sig::Value(vec![Ratio::FULL, Ratio::ZERO]));
}

#[test]
fn other_processors_or_counters_that_go_back_are_a_new_beginning() {
    let mut system = System::new();
    let half = |second| lp(second, [50, 0, 0]);
    let mut total = |second, per_lp| cpu(&mut system, second, per_lp).data;
    let total_of = |sample: Sig<Arc<CpuSample>>| sample.and_then(|sample| sample.total);
    let missing = Sig::Unavailable(NOT_YET);
    total(1, vec![half(1)]);
    assert_eq!(total_of(total(2, vec![half(2)])), Ratio::of(1., 2.));
    assert_eq!(total_of(total(3, vec![half(3), half(3)])), missing);
    assert_eq!(
        total_of(total(4, vec![half(4), half(4)])),
        Ratio::of(1., 2.)
    );
    assert_eq!(total_of(total(5, vec![half(5)])), missing);
    // It counts like at second 1 again.
    assert_eq!(total_of(total(6, vec![half(1)])), missing);
    assert_eq!(total_of(total(7, vec![half(2)])), Ratio::of(1., 2.));
    assert_eq!(total(8, Vec::new()), Sig::Unavailable(FAILED));
}

#[test]
fn the_real_speed_counts_if_somebody_measures_it() {
    let power = |max_mhz, current_mhz| RawProcessorPower {
        max_mhz,
        limit_mhz: 0,
        current_mhz,
    };
    let mut raw = RawTick {
        cpu: new(
            1,
            Ok(RawCpu {
                per_lp: vec![RawLp::default()],
            }),
        ),
        processor_power: new(
            1,
            Ok(vec![power(3000, 1200), power(2000, 800), power(0, 0)]),
        ),
        ..Default::default()
    };
    let mut system = System::new();
    let mut mhz = |raw: &RawTick| take(&mut system, 1, raw).0.get().unwrap().mhz;
    let speed = |value, nominal| Timed::new(Mono(1000), Mhz { value, nominal });
    assert_eq!(mhz(&raw), speed(1000., true));
    raw.page_counters = new(
        1,
        Ok(RawPageCounters {
            utility: Sig::Value(130.),
            performance: Sig::Value(150.),
            memory: Sig::Unavailable(FAILED),
        }),
    );
    assert_eq!(mhz(&raw), speed(3750., false));
    // Found on a runner: a broken counter, and the speed would have been infinite.
    raw.page_counters = new(
        1,
        Ok(RawPageCounters {
            utility: Sig::Value(130.),
            performance: Sig::Value(f32::MAX),
            memory: Sig::Unavailable(FAILED),
        }),
    );
    assert_eq!(mhz(&raw), speed(1000., true));
    raw.page_counters = new(1, Err(FAILED));
    assert_eq!(mhz(&raw), speed(1000., true));
    raw.processor_power = new(1, Ok(vec![power(0, 0)]));
    assert_eq!(mhz(&raw).val, Sig::Unavailable(Why::NotSupported));
}

#[test]
fn one_processor_at_full_speed_means_that_nothing_is_limited() {
    let limit = |limits: &[(u32, u32)]| {
        let lps = limits.iter().map(|(limit_mhz, max_mhz)| RawProcessorPower {
            max_mhz: *max_mhz,
            limit_mhz: *limit_mhz,
            current_mhz: 0,
        });
        speed_limit(&lps.collect::<Vec<_>>())
    };
    assert_eq!(
        limit(&[(1500, 3000), (3000, 3000)]),
        Sig::Value(Ratio::FULL)
    );
    assert_eq!(
        limit(&[(1500, 3000), (600, 3000), (0, 3000)]),
        Ratio::of(1., 2.)
    );
    assert_eq!(
        limit(&[(0, 3000), (800, 0)]),
        Sig::Unavailable(Why::NotSupported)
    );
}

#[test]
fn of_several_zones_the_slowest_counts() {
    let zone = |name: &str, limit, reason, temp| RawThermalZone {
        name: name.into(),
        limit_percent: limit,
        reason: Sig::Value(reason),
        temp: Sig::Value(temp),
    };
    let sample = thermal_sample(&[
        zone("B", Sig::Value(80), ThermalSample::HEAT, 3132),
        zone("C", Sig::Unavailable(FAILED), ThermalSample::ELECTRICAL, 0),
        zone("A", Sig::Value(100), 0, 2732),
    ]);
    assert_eq!(sample.limit, Ratio::of(80., 100.));
    assert_eq!(
        sample.reason,
        Sig::Value(ThermalSample::HEAT | ThermalSample::ELECTRICAL)
    );
    let zones = sample.zones.iter().map(|zone| (&*zone.name, zone.temp));
    let expected = [
        ("A", Sig::Value(DeciC(0))),
        ("B", Sig::Value(DeciC(400))),
        ("C", Sig::Unavailable(FAILED)),
    ];
    assert_eq!(zones.collect::<Vec<_>>(), expected);
    assert_eq!(
        thermal_sample(&[]).limit,
        Sig::Unavailable(Why::NotSupported)
    );
}

#[test]
fn paging_starts_again_without_the_rest_of_the_memory() {
    let mut system = System::new();
    let mut mem = |second, available, paging: u32| {
        let memory = RawMem {
            total: 100,
            available,
            commit: Sig::Value(7),
            commit_limit: Sig::Unavailable(FAILED),
            paged_pool: Sig::Value(0),
            nonpaged_pool: Sig::Value(0),
            paging: Sig::Value(RawPaging {
                read_ops: paging,
                pages_read: paging * 2,
                pages_written: paging * 4,
            }),
        };
        let raw = RawTick {
            mem: new(second, Ok(memory)),
            ..Default::default()
        };
        let shown = take(&mut system, second, &raw).1.data;
        shown.map(|mem| (mem.available, mem.page_reads, mem.pages))
    };
    let missing = Sig::Unavailable(NOT_YET);
    assert_eq!(mem(1, 40, 500), Sig::Value((40, missing, missing)));
    assert_eq!(
        mem(3, 40, 520),
        Sig::Value((40, Sig::Value(10.), Sig::Value(60.)))
    );
    assert_eq!(mem(4, 40, 3), Sig::Value((40, missing, missing)));
    // There cannot be more memory free than there is.
    assert_eq!(mem(5, 101, 3), Sig::Unavailable(FAILED));
}

#[test]
fn the_mode_and_the_battery_are_told_one_by_one() {
    let mut system = System::new();
    let table = Timetable::idle(Mono(0));
    let mut power = |second: u64, raw: RawTick| {
        system.take(&raw);
        system.power(Moment {
            now: Mono(second * 1000),
            filetime: 0,
            table: &table,
        })
    };
    assert_eq!(
        power(1, RawTick::default()),
        Sec::missing(Mono(1000), NOT_YET)
    );
    let mode = RawTick {
        power_mode: new(2, Ok(PowerMode::Saver)),
        ..Default::default()
    };
    // It stands until the next one comes, however long that takes.
    for second in [2, 9999] {
        let told = power(second, mode.clone());
        assert_eq!(told.at, Mono(2000));
        let sample = told.get().unwrap();
        assert_eq!(sample.mode, Sig::Value(PowerMode::Saver));
        assert_eq!(sample.source, Sig::Unavailable(NOT_YET));
    }
}
