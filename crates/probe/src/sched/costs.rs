//! What the probe itself costs.
//!
//! A cycle is not always worth the same time, because the speed of the processor changes. So the
//! cycles of a collector are compared with those of all processes together, idle time included: they
//! are what all logical processors did in the same time.

use std::{collections::HashMap, sync::Arc, time::Duration};
use tasklumen_core::model::{
    Mono, ProcId,
    raw::{RawProcs, Reading},
};

/// Turns cycles into time. It needs two lists of processes.
#[derive(Debug)]
pub(crate) struct Costs {
    logical: u32,
    last: Option<Totals>,
}

#[derive(Debug)]
struct Totals {
    at: Mono,
    idle: u64,
    processes: HashMap<ProcId, u64>,
}

/// What a cycle was worth between two lists of processes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Price {
    ms_per_cycle: f64,
    /// Between the two lists.
    pub(crate) time: Duration,
}

impl Price {
    /// Milliseconds of one logical processor.
    pub(crate) fn ms(self, cycles: u64) -> f64 {
        cycles as f64 * self.ms_per_cycle
    }
}

impl Costs {
    pub(crate) fn new(logical: u32) -> Self {
        Self {
            logical,
            last: None,
        }
    }

    /// Takes the next list. `None`: it is the first one, or Windows did not count any cycles.
    pub(crate) fn price(&mut self, list: &Reading<Arc<RawProcs>>) -> Option<Price> {
        let Ok(procs) = &list.data else {
            return None;
        };
        let now = Totals {
            at: list.at,
            idle: procs.idle_cycles,
            processes: procs.rows.iter().map(|row| (row.id, row.cycles)).collect(),
        };
        let last = self.last.replace(now)?;
        let time = list.at.since(last.at);
        // A process that was not in the list before did everything since then.
        let cycles = procs
            .rows
            .iter()
            .map(|row| {
                let before = last.processes.get(&row.id).copied().unwrap_or(0);
                row.cycles.saturating_sub(before)
            })
            .fold(
                procs.idle_cycles.saturating_sub(last.idle),
                u64::saturating_add,
            );
        (cycles > 0 && !time.is_zero()).then(|| Price {
            ms_per_cycle: time.as_secs_f64() * 1000.0 * f64::from(self.logical) / cycles as f64,
            time,
        })
    }

    /// The PC slept. What lies on both sides of that cannot be compared.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::tests::process;
    use tasklumen_core::model::Why;

    fn list(at: u64, idle: u64, processes: &[(u32, u64)]) -> Reading<Arc<RawProcs>> {
        let rows = processes.iter().map(|(pid, cycles)| {
            let mut row = process(ProcId {
                pid: *pid,
                start: 1,
            });
            row.cycles = *cycles;
            row
        });
        Reading {
            at: Mono(at),
            data: Ok(Arc::new(RawProcs {
                rows: rows.collect(),
                idle_cycles: idle,
                ..RawProcs::default()
            })),
        }
    }

    #[test]
    fn the_cost_is_a_share_of_all_cycles() {
        let mut costs = Costs::new(4);
        assert_eq!(costs.price(&list(0, 1000, &[(1, 500), (2, 900)])), None);
        // In two seconds: 6000 idle, 1000 in the first process, 1000 in a new one. The second one
        // has ended. That is what four processors did in 8000 ms.
        let price = costs.price(&list(2000, 7000, &[(1, 1500), (3, 1000)]));
        let price = price.unwrap();
        assert_eq!(price.time, Duration::from_secs(2));
        assert!((price.ms(8000) - 8000.0).abs() < 1e-6);
        assert!((price.ms(5) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn without_two_lists_there_is_no_cost() {
        let mut costs = Costs::new(4);
        costs.price(&list(0, 10, &[]));
        let failed = Reading {
            at: Mono(500),
            data: Err(Why::SourceFailed),
        };
        assert_eq!(costs.price(&failed), None);
        // The one before is still good for the next one.
        let price = costs.price(&list(1000, 20, &[])).unwrap();
        assert_eq!(price.time, Duration::from_secs(1));
        // Nobody counted.
        assert_eq!(costs.price(&list(2000, 20, &[])), None);
        costs.forget();
        assert_eq!(costs.price(&list(3000, 30, &[])), None);
    }
}
