//! The performance counters of Windows, for what nothing else tells.

use super::{Collect, Entry};
use crate::{late::counters::Counters, rounds::Turn, shared::Role};
use tasklumen_core::model::{
    Collector, MemParts, Row, SignalId, SignalSet, Why,
    raw::{RawPageCounters, RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::PageCounters,
    role: Role::Device,
    rows: &[Row::PagePdh],
    signals: SignalSet::of(&[SignalId::CpuSpeed, SignalId::MemComposition]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::<PageCounters>::default(),
};

/// The order of [`COUNTERS`].
const UTILITY: usize = 0;
const PERFORMANCE: usize = 1;
const STANDBY: [usize; 3] = [2, 3, 4];
const MODIFIED: usize = 5;
const FREE: usize = 6;

const COUNTERS: [&str; 7] = [
    r"\Processor Information(_Total)\% Processor Utility",
    r"\Processor Information(_Total)\% Processor Performance",
    r"\Memory\Standby Cache Reserve Bytes",
    r"\Memory\Standby Cache Normal Priority Bytes",
    r"\Memory\Standby Cache Core Bytes",
    r"\Memory\Modified Page List Bytes",
    r"\Memory\Free & Zero Page List Bytes",
];

/// They are opened when somebody needs them, and closed by [`Collect::rest`].
#[derive(Default)]
struct PageCounters(Option<Counters>);

impl Collect for PageCounters {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            page_counters: turn.run(Collector::PageCounters, || self.read()),
            ..RawTick::default()
        });
    }

    fn rest(&mut self) {
        self.0 = None;
    }
}

impl PageCounters {
    fn read(&mut self) -> Result<RawPageCounters, Why> {
        let counters = match &self.0 {
            Some(counters) => counters,
            None => self.0.insert(Counters::open(&COUNTERS)?),
        };
        counters.read()?;
        let percent = |counter| counters.number(counter).map(|it| it as f32).into();
        // They are whole numbers, and smaller than the memory of any PC.
        let bytes = |counter| counters.number(counter).map(|it| it as u64);
        let memory = || {
            let standby: Result<Vec<u64>, Why> = STANDBY.into_iter().map(bytes).collect();
            Ok(MemParts {
                standby: standby?.into_iter().fold(0, u64::saturating_add),
                modified: bytes(MODIFIED)?,
                free: bytes(FREE)?,
            })
        };
        Ok(RawPageCounters {
            utility: percent(UTILITY),
            performance: percent(PERFORMANCE),
            memory: memory().into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread::sleep, time::Duration};

    #[test]
    fn the_second_reading_knows_the_speed() {
        let mut counters = PageCounters::default();
        let first = counters.read().unwrap();
        let memory = first.memory.into_value().unwrap();
        let available = crate::win::sampling::memory().unwrap().1 as f64;
        let sum = (memory.standby + memory.free) as f64;
        assert!((sum / available - 1.).abs() < 0.1, "{memory:?} {available}");
        assert_eq!(first.utility.into_value(), None);
        sleep(Duration::from_millis(100));
        let second = counters.read().unwrap();
        assert!(second.performance.into_value().unwrap() > 0.);
        counters.rest();
        assert!(counters.0.is_none());
    }
}
