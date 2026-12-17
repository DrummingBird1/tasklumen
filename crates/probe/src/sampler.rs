//! The thread that reads processor, memory and processes, and makes the snapshots.
//!
//! It waits for nobody. What the other threads read is taken as it is there, with its own time.

mod crews;
mod judge;
mod plan;
mod sleep;

pub(crate) use judge::Judge;

use crate::{
    collect::{Entry, windows},
    crew::{Crew, Woken},
    jobs::{Source, Spent},
    rounds::{Caller, Rounds},
    sched::{Costs, Price},
    shared::{Change, Role, Shared},
    win::{Alarm, calendar, thread_cycles},
};
use crews::Crews;
use judge::Judged;
use plan::Planner;
use sleep::Sleep;
use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    time::Duration,
};
use tasklumen_core::model::{
    Collector, CollectorCost, Mono, Row, Sig, SignalId, Why,
    raw::{New, RawTick, Reading},
};

/// Begins at once. From now on the sampler also looks after the thread that asks drivers.
pub(crate) fn start(
    shared: Arc<Shared>,
    entries: &'static [Entry],
    device: Crew,
    judge: Judge,
) -> io::Result<()> {
    Role::Sampler.spawn(move || {
        shared.enlist(Role::Sampler);
        Sampler::new(shared, entries, vec![device], judge).work();
    })
}

struct Sampler {
    shared: Arc<Shared>,
    entries: &'static [Entry],
    crews: Crews,
    rounds: Rounds,
    planner: Planner,
    judge: Judge,
    sleep: Sleep,
    costs: Costs,
}

impl Sampler {
    /// The second snapshot is the first one with a load.
    const START: u64 = 2;

    fn new(shared: Arc<Shared>, entries: &'static [Entry], crews: Vec<Crew>, judge: Judge) -> Self {
        let own = entries.iter().filter(|entry| entry.role == Role::Sampler);
        let logical = shared.statics().cpu.logical;
        Self {
            rounds: Rounds::new(own, &shared),
            planner: Planner::new(&shared.orders(), logical),
            sleep: Sleep::new(&shared.clock),
            costs: Costs::new(logical),
            crews: Crews::new(crews),
            shared,
            entries,
            judge,
        }
    }

    /// The whole life of the thread.
    fn work(mut self) {
        let shared = self.shared.clone();
        let alarm = Alarm::new();
        let mut broken = false;
        while !shared.stopping() {
            let next = catch_unwind(AssertUnwindSafe(|| self.tick()));
            if next.is_err() && !broken {
                log::error!("a snapshot is missing because of a mistake");
            }
            broken = next.is_err();
            let next = next.unwrap_or_else(|_| {
                let later = shared.clock.now().plus(Duration::from_secs(1));
                Some(later)
            });
            let time = next.map(|next| next.plus(shared.lag()).since(shared.clock.now()));
            alarm.wait(shared.bell(Role::Sampler), time, shared.delay());
        }
    }

    /// Does everything that has to be done now, and says when there is more.
    fn tick(&mut self) -> Option<Mono> {
        if let Some((now, raw)) = self.read() {
            self.conclude(now, raw);
        }
        let orders = self.shared.orders();
        if orders.settled.is_some() {
            self.crews.complete(&self.shared, self.entries);
        }
        self.crews.supervise();
        self.rounds.follow(&orders, self.shared.clock.now());
        let change = self.shared.next_change(Role::Sampler);
        self.rounds.next().into_iter().chain(change).min()
    }

    /// Reads what is due, and takes what the other threads have read since the last time. With the
    /// moment at which that began. `None`: nothing was due.
    fn read(&mut self) -> Option<(Mono, RawTick)> {
        let changes = self.shared.changes(Role::Sampler);
        self.notice_sleep(changes.contains(Change::Resumed));
        self.plan();
        let begin = self.shared.clock.now();
        let caller = Caller::Sampler(&self.shared);
        if !self.rounds.run(caller, changes, Woken::Time, || {}) {
            return None;
        }
        // The PC can fall asleep between two calls.
        self.notice_sleep(false);
        let mut raw = self.shared.take();
        forget_counters(&mut raw, self.planner.awake_since);
        raw.filetime = calendar();
        if self.judge.last == 0 {
            // The thread that looks at windows begins only later.
            let front = || windows::front();
            raw.front = Some(self.shared.jobs.run(windows::FRONT, front));
        }
        Some((begin.max(self.planner.awake_since), raw))
    }

    /// Makes the snapshot, and everything that follows from it.
    fn conclude(&mut self, now: Mono, mut raw: RawTick) {
        if let Some(Reading { data: Ok(list), .. }) = &raw.procs {
            self.shared.set_sweep(list.clone());
            let startup = &self.shared.startup;
            self.shared.jobs.run(Source::STARTUP_LOG, || {
                startup.observe(list, &self.shared);
                Ok(())
            });
        }
        self.account(now, &mut raw);
        self.planner.learn(&raw);

        let marks = self.shared.take_marks();
        let before = thread_cycles();
        let Judged {
            snapshot,
            pending,
            shown,
        } = self.judge.judge(now, &raw, &self.planner.table, &marks);
        let cycles = thread_cycles().saturating_sub(before);
        // This work was done because of what was read.
        let reason = match raw.procs {
            Some(_) => Collector::Processes,
            None => Collector::Cpu,
        };
        self.shared.jobs.charge(reason, cycles);

        (self.planner.pending, self.planner.shown) = (pending, shown);
        if self.judge.last == Self::START {
            self.planner.begin();
        }
        // Whoever wakes up because of the snapshot finds the orders that belong to it.
        self.plan();
        self.shared.publish(Arc::new(snapshot));
    }

    /// Decides again what everybody has to do. If that is the same as before, nobody notices.
    fn plan(&mut self) {
        let now = self.shared.clock.now();
        let (orders, situation) = self.planner.plan(now, self.shared.wishes());
        self.shared.set_situation(situation);
        self.shared.give(orders);
    }

    /// Looks at the clocks. `reported`: Windows says that the PC woke up.
    fn notice_sleep(&mut self, reported: bool) {
        let Some(now) = self.sleep.over(&self.shared.clock, reported) else {
            return;
        };
        self.planner.slept(now);
        self.judge.slept(now);
        // There is no price for these cycles any more.
        self.costs.forget();
        self.shared.jobs.take();
    }

    /// With every list of processes it is known what the probe cost since the one before.
    fn account(&mut self, now: Mono, raw: &mut RawTick) {
        let Some(list) = &raw.procs else {
            return;
        };
        let price = self.costs.price(list);
        let spent = self.shared.jobs.take();
        if let Some(price) = price {
            self.govern(now, price, &spent);
        }
        let cost = |spent: &Spent| CollectorCost {
            collector: spent.source.collector,
            device: spent.source.device,
            cost_ms: price
                .filter(|_| spent.runs > 0)
                .map(|price| (price.ms(spent.cycles) / f64::from(spent.runs)) as f32)
                .map_or(Sig::Unavailable(Why::NotSampledYet), Sig::Value),
            stretched: self
                .main_row(spent.source)
                .map_or(1, |row| self.planner.table.stretched(row)),
            state: spent.state,
            error: spent.error,
        };
        raw.health = Spent::together(&spent).iter().map(cost).collect();
    }

    /// Tells the planner what everything cost, so that it can slow something down.
    fn govern(&mut self, now: Mono, price: Price, spent: &[Spent]) {
        let Planner { table, pending, .. } = &self.planner;
        // A rule needs these readings for a moment. It ends by itself.
        let only_now =
            |collector| collector == Collector::GpuProcesses && pending.contains(SignalId::ProcGpu);
        let cost = |spent: &Spent| {
            let row = self.main_row(spent.source)?;
            // What is read only once cannot be read less often.
            table.period(row)?;
            (!only_now(spent.source.collector)).then(|| (row, price.ms(spent.cycles)))
        };
        let costs: Vec<_> = spent.iter().filter_map(cost).collect();
        self.planner.spent(now, price.time, costs);
    }

    /// The row that becomes slower if this source costs too much. A question has none: somebody
    /// asked for it.
    fn main_row(&self, source: Source) -> Option<Row> {
        self.entries
            .iter()
            .find(|entry| entry.collector == source.collector)
            .and_then(|entry| entry.rows.first().copied())
    }
}

/// After a sleep, the counters from before it must not be compared with anything. The rest still
/// counts: it was reported or read only once, and nobody would send it again.
fn forget_counters(raw: &mut RawTick, awake_since: Mono) {
    fn forget<T>(reading: &mut New<T>, awake_since: Mono) {
        reading.take_if(|reading| reading.at < awake_since);
    }
    forget(&mut raw.cpu, awake_since);
    forget(&mut raw.mem, awake_since);
    forget(&mut raw.procs, awake_since);
    raw.disks.retain(|(_, reading)| reading.at >= awake_since);
    forget(&mut raw.nics, awake_since);
    forget(&mut raw.tcp, awake_since);
    forget(&mut raw.gpus, awake_since);
    forget(&mut raw.gpu_procs, awake_since);
    forget(&mut raw.page_counters, awake_since);
    forget(&mut raw.extra, awake_since);
}

#[cfg(test)]
mod tests;
