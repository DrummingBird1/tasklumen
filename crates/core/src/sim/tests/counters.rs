//! On a real PC a counter never goes back, whatever happens. All arithmetic relies on that.

use super::{meter::Meter, ordinary, story};
use crate::{
    model::raw::{New, RawTick},
    sim::{Pc, disk},
};
use std::collections::HashMap;

/// What is counted, and whose it is.
type Owner = (&'static str, u64, u64);

/// Every counter of a reading. Those of the second list have only 32 bits, as in Windows, and may
/// start again from 0.
#[derive(Default)]
struct Counters {
    long: Vec<((Owner, usize), u64)>,
    short: Vec<((Owner, usize), u32)>,
}

impl Counters {
    fn add(&mut self, owner: Owner, counters: &[u64]) {
        let places = counters.iter().enumerate();
        self.long
            .extend(places.map(|(place, counter)| ((owner, place), *counter)));
    }

    fn add_short(&mut self, owner: Owner, counters: &[u32]) {
        let places = counters.iter().enumerate();
        self.short
            .extend(places.map(|(place, counter)| ((owner, place), *counter)));
    }

    fn of(tick: &RawTick) -> Self {
        let mut all = Self::default();
        all.of_the_pc(tick);
        all.of_devices(tick);
        all.of_processes(tick);
        all
    }

    fn of_the_pc(&mut self, tick: &RawTick) {
        let lps = data(&tick.cpu).map(|cpu| &cpu.per_lp);
        for (place, lp) in lps.into_iter().flatten().enumerate() {
            let times = [lp.idle, lp.kernel, lp.user, lp.dpc, lp.interrupt];
            self.add(("processor", place as u64, 0), &times.map(|ticks| ticks.0));
        }
        if let Some(paging) = data(&tick.mem).and_then(|mem| mem.paging.value()) {
            let counters = [paging.read_ops, paging.pages_read, paging.pages_written];
            self.add_short(("paging", 0, 0), &counters);
        }
    }

    fn of_devices(&mut self, tick: &RawTick) {
        for (id, now) in &tick.disks {
            let owner = ("disk", id.number.into(), 0);
            let now = now.data.as_ref().expect("nothing hides it");
            let times = [now.read_time, now.write_time, now.idle_time, now.query_time];
            self.add(owner, &[now.bytes.read, now.bytes.write]);
            self.add(("disk time", owner.1, 0), &times.map(|ticks| ticks.0));
            self.add_short(owner, &[now.read_ops, now.write_ops]);
        }
        for nic in data(&tick.nics).into_iter().flatten() {
            self.add(("network", nic.id.0, 0), &[nic.rx, nic.tx]);
        }
        if let Some(tcp) = data(&tick.tcp) {
            self.add(("segments", 0, 0), &[tcp.v4.sent, tcp.v6.sent]);
            self.add_short(("segments", 0, 0), &[tcp.v4.resent, tcp.v6.resent]);
        }
        for card in data(&tick.gpus).into_iter().flatten() {
            let engines = card.engines.iter();
            let engines = engines.filter_map(|engine| Some(engine.running.value()?.0));
            let engines: Vec<u64> = engines.collect();
            self.add(("graphics card", card.id.0, 0), &engines);
        }
    }

    fn of_processes(&mut self, tick: &RawTick) {
        if let Some(list) = data(&tick.procs) {
            let started = list.last_number.expect("this version of Windows tells it");
            self.add(("list", 0, 0), &[list.idle_cycles, started]);
            for row in &list.rows {
                let owner = ("process", row.id.start, row.id.pid.into());
                let (io, disk) = (row.io, row.disk.value().expect("nothing hides it"));
                let counters = [
                    row.cycles,
                    row.user.0,
                    row.kernel.0,
                    row.ws_peak,
                    io.read_ops,
                    io.write_ops,
                    io.other_ops,
                    io.read,
                    io.write,
                    io.other,
                    disk.read,
                    disk.write,
                ];
                self.add(owner, &counters);
                self.add_short(owner, &[row.faults, row.hard_faults]);
            }
        }
        for row in data(&tick.gpu_procs).into_iter().flatten() {
            let engine = row.gpu.0 << 8 | u64::from(row.engine);
            let owner = ("engine", row.pid.into(), engine);
            self.add(owner, &[row.running.0, row.clock.0]);
        }
        for row in data(&tick.extra).into_iter().flat_map(|extra| &extra.procs) {
            let owner = ("traffic", row.id.start, row.id.pid.into());
            let counters = [row.net_rx, row.net_tx, row.disk_read, row.disk_write];
            let counters = counters.map(|counter| counter.expect("the service measures it"));
            self.add(owner, &counters);
        }
    }
}

fn data<T>(reading: &New<T>) -> Option<&T> {
    reading.as_ref()?.data.as_ref().ok()
}

#[test]
fn no_counter_ever_goes_back() {
    let mut scenarios = [
        "the laptop was closed for a while",
        "the clock is set back by an hour",
        "many apps start after the sign-in on a hard disk",
        "files are copied to a slow memory stick",
        "a disk that needs five seconds for everything",
        "more than 64 processors, and all of them are busy",
        "a VPN that carries everything a second time",
        "a picture that fills the graphics memory",
        "somebody else signs in too",
    ]
    .map(story)
    .to_vec();
    // The time of its transfers must not shrink when it is fast again.
    let slow = disk('C').is_busy(0.9, 60.0);
    scenarios.push(ordinary(Pc::laptop()).during(5..20, slow));
    for scenario in scenarios {
        let name = scenario.name();
        let mut meter = Meter::new(&scenario, 5);
        let (mut long, mut short) = (HashMap::new(), HashMap::new());
        // Between the full seconds too.
        let steps = 1..=scenario.length_s() * 1000 / 700;
        for ms in [0, 150].into_iter().chain(steps.map(|step| step * 700)) {
            let Some(tick) = meter.read(ms) else {
                continue;
            };
            let now = Counters::of(&tick);
            let count = now.long.len();
            let now_long: HashMap<_, _> = now.long.into_iter().collect();
            assert_eq!(now_long.len(), count, "{name}: two have the same id");
            for (owner, counter) in now_long {
                let before = long.insert(owner, counter).unwrap_or_default();
                assert!(
                    before <= counter,
                    "{name}, {ms} ms, {owner:?}: {before} {counter}"
                );
            }
            for (owner, counter) in now.short {
                let before = short.insert(owner, counter).unwrap_or(counter);
                assert!(
                    counter.wrapping_sub(before) < 1 << 31,
                    "{name}, {ms} ms, {owner:?}: {before} {counter}"
                );
            }
        }
    }
}
