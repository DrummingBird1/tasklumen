//! Makes the calls of the collectors. It measures what they cost, and one that does not work cannot
//! disturb the others.

use crate::win::{Clock, take_error_number, thread_cycles};
use parking_lot::Mutex;
use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    time::Duration,
};
use tasklumen_core::model::{Collector, CollectorState, Mono, Why, raw::Reading};

/// What a call reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Source {
    pub(crate) collector: Collector,
    /// A collector that makes several different calls gives each of them a number, from 1 on.
    /// Otherwise one that works would hide another one that always fails.
    part: u8,
    /// For devices that are read one by one: the number of the disk, or the id of the graphics
    /// card. Then one that hangs does not stop the others. Each kind of question has a number too.
    pub(crate) device: Option<u64>,
}

impl Source {
    pub(crate) const fn of(collector: Collector, device: u64) -> Self {
        Self {
            collector,
            part: 0,
            device: Some(device),
        }
    }

    pub(crate) const fn part(collector: Collector, part: u8) -> Self {
        Self {
            collector,
            part,
            device: None,
        }
    }
}

impl From<Collector> for Source {
    fn from(collector: Collector) -> Self {
        Self::part(collector, 0)
    }
}

/// What a source cost since the last time that somebody asked, and how it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spent {
    pub(crate) source: Source,
    /// Processor cycles. Compare them with the cycles of all processes in the same time.
    pub(crate) cycles: u64,
    pub(crate) runs: u32,
    pub(crate) state: CollectorState,
    /// The number that Windows gave to the last error.
    pub(crate) error: Option<u32>,
}

impl Spent {
    /// The same for a collector as a whole, or for one of its devices. Of its calls, the one in the
    /// worst state decides.
    pub(crate) fn together(all: &[Self]) -> Vec<Self> {
        let mut whole: Vec<Self> = Vec::new();
        for spent in all {
            let same = |other: &&mut Self| {
                other.source.collector == spent.source.collector
                    && other.source.device == spent.source.device
            };
            let Some(sum) = whole.iter_mut().find(same) else {
                whole.push(*spent);
                continue;
            };
            sum.cycles = sum.cycles.saturating_add(spent.cycles);
            sum.runs = sum.runs.saturating_add(spent.runs);
            if how_bad(spent.state) > how_bad(sum.state) {
                (sum.state, sum.error) = (spent.state, spent.error);
            }
        }
        whole
    }
}

fn how_bad(state: CollectorState) -> (u8, u32) {
    match state {
        CollectorState::Working => (0, 0),
        CollectorState::Retrying(times) => (1, times),
        CollectorState::Stuck => (2, 0),
        CollectorState::Off => (3, 0),
    }
}

/// The books of all sources.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    clock: Clock,
    records: Mutex<BTreeMap<Source, Record>>,
}

#[derive(Debug, Default)]
struct Record {
    cycles: u64,
    runs: u32,
    failure: Option<Failure>,
    /// The call has not come back for a long time.
    stuck: bool,
    /// It has a mistake. Nobody knows in which state that left it.
    off: bool,
}

/// The last attempts, if none of them worked.
#[derive(Clone, Copy, Debug)]
struct Failure {
    why: Why,
    error: Option<u32>,
    /// In a row.
    times: u32,
    last: Mono,
}

impl Failure {
    fn rests(&self, now: Mono) -> bool {
        self.times >= Jobs::PATIENCE && now.since(self.last) < Jobs::REST
    }
}

impl Jobs {
    /// After this many failures in a row, a source is asked only once in a while.
    const PATIENCE: u32 = 5;
    pub(crate) const REST: Duration = Duration::from_secs(60);
    /// Who failed and was not asked for so long is gone: a disk that was pulled out, or a graphics
    /// card that got a new number. Whoever still fails is asked more often than that.
    const GONE: Duration = Duration::from_secs(30 * 60);

    pub(crate) fn new(clock: Clock) -> Self {
        Self {
            clock,
            records: Mutex::default(),
        }
    }

    /// Makes the call, unless the source is known not to work. Then the answer is the same as the
    /// last time.
    pub(crate) fn run<T>(
        &self,
        source: impl Into<Source>,
        call: impl FnOnce() -> Result<T, Why>,
    ) -> Reading<T> {
        let source = source.into();
        let start = self.clock.now();
        if let Some(why) = self.known_failure(source, start) {
            return Reading {
                at: start,
                data: Err(why),
            };
        }
        // An older error has nothing to do with this call.
        take_error_number();
        let before = thread_cycles();
        let result = catch_unwind(AssertUnwindSafe(call));
        let cycles = thread_cycles().saturating_sub(before);
        let error = take_error_number();
        let at = self.clock.now();

        let off = result.is_err();
        let data = result.unwrap_or(Err(Why::SourceFailed));
        let mut records = self.records.lock();
        let record = records.entry(source).or_default();
        record.cycles = record.cycles.saturating_add(cycles);
        record.runs = record.runs.saturating_add(1);
        // Another thread can have found the mistake while this call was still on its way.
        record.off |= off;
        record.failure = match data {
            // The first of two readings is no failure.
            Ok(_) | Err(Why::NotSampledYet) => None,
            Err(why) => Some(Failure {
                why,
                error,
                times: record.failure.map_or(1, |old| old.times.saturating_add(1)),
                last: at,
            }),
        };
        drop(records);
        if off {
            log::error!("{source:?} has a mistake and is not used any more");
        }
        Reading { at, data }
    }

    /// What was spent since the last call. Sources that neither ran nor have a problem are not in
    /// it.
    pub(crate) fn take(&self) -> Vec<Spent> {
        let now = self.clock.now();
        let mut records = self.records.lock();
        let spent = records
            .iter()
            .map(|(source, record)| Spent {
                source: *source,
                cycles: record.cycles,
                runs: record.runs,
                state: record.state(),
                error: record.failure.and_then(|failure| failure.error),
            })
            .collect();
        records.retain(|source, record| {
            record.cycles = 0;
            record.runs = 0;
            // Devices come and go, so nothing is kept of those that work.
            match record.state() {
                CollectorState::Working => false,
                CollectorState::Retrying(_) => {
                    let last = record.failure.map_or(now, |failure| failure.last);
                    source.device.is_none() || now.since(last) < Self::GONE
                }
                CollectorState::Stuck | CollectorState::Off => true,
            }
        });
        spent
    }

    /// Counts work that was done because of a source, but not in one of its calls.
    pub(crate) fn charge(&self, source: impl Into<Source>, cycles: u64) {
        let mut records = self.records.lock();
        let record = records.entry(source.into()).or_default();
        record.cycles = record.cycles.saturating_add(cycles);
    }

    /// A call does not come back. Nobody tries the same again until [`Self::came_back`].
    pub(crate) fn hangs(&self, source: Source) {
        self.records.lock().entry(source).or_default().stuck = true;
    }

    pub(crate) fn came_back(&self, source: Source) {
        if let Some(record) = self.records.lock().get_mut(&source) {
            record.stuck = false;
        }
    }

    /// Windows says that something changed, so whoever rests after its failures gets another try at
    /// once.
    pub(crate) fn try_again(&self, collector: Collector) {
        let mut records = self.records.lock();
        let own = records.iter_mut().filter(|(s, _)| s.collector == collector);
        for failure in own.filter_map(|(_, record)| record.failure.as_mut()) {
            failure.times = failure.times.min(Self::PATIENCE.saturating_sub(1));
        }
    }

    /// A collector has a mistake outside of its calls. Nobody uses it again.
    pub(crate) fn switch_off(&self, source: impl Into<Source>) {
        self.records.lock().entry(source.into()).or_default().off = true;
    }

    pub(crate) fn is_off(&self, source: impl Into<Source>) -> bool {
        let records = self.records.lock();
        records.get(&source.into()).is_some_and(|record| record.off)
    }

    fn known_failure(&self, source: Source, now: Mono) -> Option<Why> {
        let records = self.records.lock();
        let record = records.get(&source)?;
        if record.off || record.stuck {
            return Some(Why::SourceFailed);
        }
        record
            .failure
            .filter(|failure| failure.rests(now))
            .map(|failure| failure.why)
    }
}

impl Record {
    fn state(&self) -> CollectorState {
        match (self.off, self.stuck, self.failure) {
            (true, _, _) => CollectorState::Off,
            (_, true, _) => CollectorState::Stuck,
            (_, _, Some(failure)) => CollectorState::Retrying(failure.times),
            (_, _, None) => CollectorState::Working,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{TestClock, why};
    use std::sync::Arc;
    use windows::Win32::Foundation::ERROR_NOT_READY;

    fn fails() -> Result<(), Why> {
        Err(why(&ERROR_NOT_READY.into()))
    }

    #[test]
    fn the_cost_of_each_source_is_counted_once() {
        let jobs = Jobs::default();
        let disk = Source::of(Collector::Disks, 1);
        assert_eq!(jobs.run(Collector::Cpu, || Ok(7)).data, Ok(7));
        jobs.run(disk, || Ok(()));
        jobs.run(disk, || Ok(()));
        let spent = jobs.take();
        let runs: Vec<_> = spent.iter().map(|s| (s.source, s.runs)).collect();
        assert_eq!(runs, [(Collector::Cpu.into(), 1), (disk, 2)]);
        assert!(spent.iter().all(|s| s.cycles > 0 && s.error.is_none()));
        assert_eq!(jobs.take(), []);
    }

    #[test]
    fn a_source_that_keeps_failing_is_asked_less_often() {
        let clock = Arc::new(TestClock::default());
        let jobs = Jobs::new(Clock::Test(clock.clone()));
        let mut asked = 0;
        let mut seconds = |count| {
            for _ in 0..count {
                let reading = jobs.run(Collector::Network, || {
                    asked += 1;
                    fails()
                });
                assert_eq!(reading.data, Err(Why::SourceFailed));
                clock.pass(1000);
            }
            asked
        };
        assert_eq!(seconds(10), Jobs::PATIENCE);
        let spent = jobs.take();
        assert_eq!(spent[0].state, CollectorState::Retrying(Jobs::PATIENCE));
        assert_eq!(spent[0].error, Some(0x8007_0015));
        // It is still in the list when nobody asks it.
        assert_eq!((jobs.take()[0].runs, jobs.take().len()), (0, 1));

        // Once a minute, to see whether it works again.
        assert_eq!(seconds(120), Jobs::PATIENCE + 2);
    }

    #[test]
    fn one_success_makes_up_for_all_failures() {
        let jobs = Jobs::default();
        for _ in 1..Jobs::PATIENCE {
            jobs.run(Collector::Power, fails);
        }
        assert_eq!(jobs.run(Collector::Power, || Ok(())).data, Ok(()));
        assert_eq!(jobs.take()[0].state, CollectorState::Working);
    }

    #[test]
    fn a_call_that_works_does_not_hide_another_one() {
        let jobs = Jobs::default();
        let [good, bad] = [1, 2].map(|part| Source::part(Collector::Network, part));
        let mut asked = 0;
        for _ in 0..100 {
            jobs.run(good, || Ok(()));
            let _ = jobs.run(bad, || {
                asked += 1;
                fails()
            });
        }
        assert_eq!(asked, Jobs::PATIENCE);
        assert_eq!(jobs.run(good, || Ok(())).data, Ok(()));
        let whole = Spent::together(&jobs.take());
        let state = CollectorState::Retrying(Jobs::PATIENCE);
        assert_eq!((whole.len(), whole[0].state), (1, state));
        assert_eq!(whole[0].runs, 101 + Jobs::PATIENCE);
        assert_eq!(whole[0].error, Some(0x8007_0015));
    }

    #[test]
    fn a_device_that_is_gone_is_forgotten() {
        let clock = Arc::new(TestClock::default());
        let jobs = Jobs::new(Clock::Test(clock.clone()));
        for card in 0..1000 {
            jobs.run(Source::of(Collector::Gpu, card), fails);
        }
        jobs.run(Collector::Power, fails);
        clock.pass(60_000);
        jobs.take();
        assert_eq!(jobs.take().len(), 1001);
        clock.pass(30 * 60_000);
        jobs.take();
        let left = jobs.take();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].source, Collector::Power.into());
    }

    #[test]
    fn a_late_success_does_not_switch_it_on_again() {
        let jobs = Jobs::default();
        let late = jobs.run(Collector::Windows, || {
            // Meanwhile another thread.
            jobs.switch_off(Collector::Windows);
            Ok(())
        });
        assert_eq!(late.data, Ok(()));
        assert!(jobs.is_off(Collector::Windows));
    }

    #[test]
    fn a_mistake_stops_only_the_collector_that_has_it() {
        let jobs = Jobs::default();
        let broken = jobs.run(Collector::Gpu, || -> Result<(), Why> { panic!("a test") });
        assert_eq!(broken.data, Err(Why::SourceFailed));
        let again = jobs.run(Collector::Gpu, || Ok(()));
        assert_eq!(again.data, Err(Why::SourceFailed));
        assert_eq!(jobs.run(Collector::Cpu, || Ok(())).data, Ok(()));
        let states: Vec<_> = jobs.take().iter().map(|s| s.state).collect();
        assert_eq!(states, [CollectorState::Working, CollectorState::Off]);

        assert!(jobs.is_off(Collector::Gpu) && !jobs.is_off(Collector::Cpu));
        jobs.switch_off(Collector::Cpu);
        assert!(jobs.run(Collector::Cpu, || Ok(())).data.is_err());
    }
}
