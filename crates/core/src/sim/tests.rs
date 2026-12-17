//! What the simulated PC has to keep, whatever happens on it.

mod counters;
mod joined;
pub(super) mod meter;
mod source;

use super::{
    play::{Play, Wishes},
    scenario::{Act, Doing},
    world::{Counter, Process, TICKS_PER_S, World},
    *,
};
use crate::{
    model::{
        ServiceLink, SignalId, Surface,
        raw::{RawProc, RawTick, Reading},
    },
    naming::Role,
};
use meter::{Meter, START};
use std::collections::{HashMap, HashSet};

/// The scenario with this name.
fn story(name: &str) -> Scenario {
    let mut all = scenarios().into_iter();
    let found = all.find(|scenario| scenario.name() == name);
    found.unwrap_or_else(|| panic!("no scenario is called {name}"))
}

fn ordinary(pc: Pc) -> Scenario {
    Scenario::on(pc, "nothing special")
}

/// All processes together do exactly what the processors, the disks, the network and the graphics
/// cards do. And all parts of the memory are exactly what is installed.
#[test]
fn everything_adds_up() {
    let mut scenarios = scenarios();
    // Nobody can have that much: the others give something back, and the page file grows.
    let greedy = app("Lanternfish Video").holds_mib(60_000);
    scenarios.push(ordinary(Pc::laptop()).from(3, greedy));
    for scenario in scenarios {
        let name = scenario.name();
        let is = |wanted: fn(Act) -> bool| scenario.steps.iter().any(|step| wanted(step.deed.0));
        // Where the scenario says how a disk works, somebody whom nobody knows works too.
        let strange_disk = is(|act| matches!(act, Act::Disk(..)));
        // This never leaves the PC.
        let inside = is(|act| matches!(act, Act::Does(_, Doing::Loopback(_) | Doing::Carries)));
        let begins = Mono(scenario.pc.up_s * 1000);
        let mut world = World::new(
            scenario.pc.clone(),
            scenario.steps.clone(),
            3,
            START,
            begins,
        );
        // The rest of a long one brings nothing new.
        for second in 1..=scenario.length_s().min(600) {
            world.go_to(second);
            let sum = |of: fn(&Process) -> Counter| -> u64 {
                let counters = world.processes.iter().map(of);
                counters.map(Counter::step).sum()
            };

            let mut worked = 0;
            let passed = if world.now.asleep { 0 } else { TICKS_PER_S };
            for lp in &world.lps {
                let times = [lp.idle, lp.kernel, lp.user, lp.dpc, lp.interrupt];
                let [idle, kernel, user, dpc, interrupt] = times.map(Counter::step);
                assert_eq!(kernel + user, passed, "{name}, {second} s");
                worked += kernel + user - idle - dpc - interrupt;
            }
            let used = sum(|process| process.user) + sum(|process| process.kernel);
            assert_eq!(worked, used, "{name}, {second} s");

            let memory = &world.memory;
            let parts = memory.standby + memory.free + world.occupied();
            assert_eq!(parts, world.pc.memory, "{name}, {second} s");
            assert_eq!(memory.available, memory.standby + memory.free);
            assert!(memory.promised <= memory.limit, "{name}, {second} s");

            let (read, written) = world.disks.iter().fold((0, 0), |sum, disk| {
                (sum.0 + disk.read.step(), sum.1 + disk.written.step())
            });
            let moved = (
                sum(|process| process.disk_read),
                sum(|process| process.disk_written),
            );
            assert!(moved.0 <= read && moved.1 <= written, "{name}, {second} s");
            assert!(
                strange_disk || moved == (read, written),
                "{name}, {second} s"
            );

            let (received, sent) = (world.wire.0.step(), world.wire.1.step());
            let traffic = (sum(|process| process.received), sum(|process| process.sent));
            assert!(
                traffic.0 >= received && traffic.1 >= sent,
                "{name}, {second} s"
            );
            assert!(inside || traffic == (received, sent), "{name}, {second} s");

            for (card, graphics) in world.graphics.iter().enumerate() {
                for (place, engine) in graphics.engines.iter().enumerate() {
                    let used = world.processes.iter().flat_map(|process| &process.engines);
                    let used = used.filter(|(on, _)| *on == (card, place));
                    let used: u64 = used.map(|(_, counter)| counter.step()).sum();
                    assert_eq!(used, engine.running.step(), "{name}, {second} s");
                }
            }
        }
    }
}

#[test]
fn the_same_seed_gives_the_same_readings() {
    let scenario = story("many apps start after the sign-in on a hard disk");
    let read = |seed| {
        let mut meter = Meter::new(&scenario, seed);
        [0, 150, 1000, 2000, 9000, 30_000].map(|ms| meter.read(ms).expect("it is time"))
    };
    let first = read(1);
    assert!(first == read(1));
    assert!(first != read(2));
}

/// Somebody who looks only now and then sees the same PC.
#[test]
fn it_does_not_matter_how_often_somebody_reads() {
    let scenario = story("a hot laptop that works");
    let last = |times: &[u64]| {
        let mut meter = Meter::new(&scenario, 1);
        let readings = times.iter().filter_map(|ms| meter.read(*ms));
        let tick = readings.last().expect("it is time");
        // Only what its busiest thread did is a difference between two lists.
        let Some(Reading { data: Ok(list), .. }) = tick.procs else {
            panic!("no list");
        };
        let rows = list.rows.iter().cloned();
        let rows = rows.map(|row| RawProc {
            busiest_thread: None,
            ..row
        });
        let rows: Vec<RawProc> = rows.collect();
        (tick.cpu, tick.mem, tick.disks, tick.nics, tick.tcp, rows)
    };
    let every_second: Vec<u64> = (0..=60).map(|second| second * 1000).collect();
    assert!(last(&every_second) == last(&[0, 150, 12_345, 47_900, 60_000]));
}

/// What is missing here would be missing in the demo, and in every test of the rules.
#[test]
fn every_kind_of_reading_comes() {
    let scenario = ordinary(Pc::desktop()).at(2, update_begins(1));
    let mut meter = Meter::new(&scenario, 1);
    meter.run(3);
    let rows = meter.world().processes.iter().map(|process| process.id);
    let rows: Vec<ProcId> = rows.collect();
    meter.shows(&rows);
    meter.read(4000);

    let RawTick {
        filetime,
        cpu,
        mem,
        procs,
        disk_counters,
        disk_list,
        disks,
        disk_temps,
        volumes,
        space,
        nics,
        tcp,
        route,
        online,
        metered,
        gpus,
        gpu_sensors,
        gpu_procs,
        gpu_proc_mem,
        processor_power,
        thermal_zones,
        page_counters,
        power_mode,
        power_source,
        windows,
        front,
        sessions,
        signin,
        services,
        restart_pending,
        ports,
        security,
        events,
        event_sources,
        identities,
        columns,
        extra,
        service,
        health,
    } = &meter.newest;
    macro_rules! there {
        ($($field:ident)*) => {
            $(assert!(
                matches!($field, Some(Reading { data: Ok(_), .. })),
                stringify!($field)
            );)*
        };
    }
    there! {
        cpu mem procs disk_counters disk_list disk_temps volumes space nics tcp route online metered
        gpus gpu_sensors gpu_procs gpu_proc_mem processor_power thermal_zones page_counters
        power_mode power_source windows front sessions signin services restart_pending ports
        security extra
    }
    assert!(*filetime > 0 && *service == Some(ServiceLink::Connected));
    assert_eq!(disks.len(), 2);
    assert!(disks.iter().all(|(_, disk)| disk.data.is_ok()));
    assert!(!events.is_empty() && !event_sources.is_empty() && !health.is_empty());
    let known: HashSet<_> = identities.iter().map(|(id, _)| *id).collect();
    assert!(rows.iter().all(|id| known.contains(id)));
    assert_eq!(columns.len(), rows.len());
}

/// A row of the process page has the name of a window, of services, of its part of the work, or of
/// its program. The demo has all of them.
#[test]
fn the_rows_need_every_kind_of_name() {
    let mut meter = Meter::new(&ordinary(Pc::desktop()), 1);
    let tick = meter.read(0).expect("the first reading");
    let Some(Reading {
        data: Ok(shown), ..
    }) = tick.windows
    else {
        panic!("no windows");
    };
    let mut windows: HashMap<u32, usize> = HashMap::new();
    for window in shown
        .tops
        .iter()
        .filter(|window| !window.flags.tool && !window.flags.owned)
    {
        *windows.entry(window.pid).or_default() += 1;
    }
    let mut kinds = HashSet::new();
    for process in &meter.world().processes {
        let count = windows.get(&process.id.pid).copied().unwrap_or_default();
        let role = Role::of(&process.card.command_line);
        kinds.insert(match process.card.services.len() {
            _ if count > 1 => "several windows".to_owned(),
            _ if count == 1 => "a window".to_owned(),
            1 => "a service".to_owned(),
            2.. => "several services".to_owned(),
            _ => role.map_or("a program".to_owned(), |role| format!("{role:?}")),
        });
    }
    // No command line says that a process is the main one.
    let roles = Role::ALL.iter().filter(|role| **role != Role::Main);
    let roles = roles.map(|role| format!("{role:?}"));
    let others = [
        "several windows",
        "a window",
        "a service",
        "several services",
        "a program",
    ];
    let wanted: HashSet<String> = roles.chain(others.map(str::to_owned)).collect();
    assert_eq!(kinds, wanted);
}

#[test]
fn the_pc_can_hide_every_value() {
    let newest = |scenario: &Scenario| {
        let mut meter = Meter::new(scenario, 1);
        meter.run(2);
        meter.newest
    };
    let open = ordinary(Pc::desktop());
    let told = newest(&open);
    for signal in SignalId::ALL {
        let hidden = newest(&open.clone().always(pc().hides(*signal)));
        assert!(hidden != told, "{signal:?}");
    }
}

#[test]
fn a_long_break_is_sleep_and_a_short_one_is_not() {
    let mut meter = Meter::new(&ordinary(Pc::laptop()), 1);
    meter.run(5);
    let worked = |meter: &Meter| {
        let lp = &meter.world().lps[0];
        lp.kernel.at(0) + lp.user.at(0)
    };
    let before = worked(&meter);
    // Nobody asked for five minutes, and everybody went on working.
    let tick = meter.read(305_000).expect("it is time");
    assert_eq!(worked(&meter) - before, 300 * TICKS_PER_S);
    assert!(tick.disk_list.is_none());

    // After a night everything is read again, as at the start. Nothing was counted in between.
    let before = worked(&meter);
    let morning = 305_000 + 8 * 3_600_000;
    let tick = meter.read(morning).expect("it is time");
    assert!(tick.disk_list.is_some());
    assert!(worked(&meter) - before <= 2 * TICKS_PER_S);
    let evening = tick.filetime - 8 * 3600 * TICKS_PER_S;
    assert_eq!(evening, meter.world().filetime(305_000));
    assert!(meter.read(morning + 100).is_none());
    assert!(meter.read(morning + 150).is_some());
    assert!(meter.read(morning + 1000).is_some());
}

#[test]
fn the_update_speed_decides_how_often_the_list_is_read() {
    let scenario = ordinary(Pc::laptop());
    let demand = Demand {
        surface: Surface::Visible,
        ..Demand::none()
    };
    let demands = [(Consumer::Window, demand)];
    let lists = |speed| {
        let mut play = Play::new(&scenario, 1, START, Mono(0));
        let pumps = (0..=80).map(|quarter| Mono(quarter * 250));
        let ticks = pumps.filter_map(|now| {
            let wishes = Wishes {
                demands: &demands,
                speed,
            };
            play.read(now, wishes)
        });
        ticks.filter(|tick| tick.procs.is_some()).count()
    };
    // Two lists at the start, and then 20 seconds. While the screen stands still, the rules go on.
    let speeds = [Speed::High, Speed::Normal, Speed::Low, Speed::Paused];
    assert_eq!(speeds.map(lists), [2 + 40, 2 + 20, 2 + 5, 2 + 4]);
}
