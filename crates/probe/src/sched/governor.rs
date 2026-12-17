//! Reads less often when the probe itself takes too much of the processor.

use smallvec::SmallVec;
use std::time::Duration;
use tasklumen_core::model::Row;

/// It looks at the average over some seconds, because a single expensive reading says little.
#[derive(Debug, Default)]
pub(crate) struct Governor {
    /// Every time that a row is in here, it runs half as often. The last one is undone first.
    steps: Vec<Row>,
    span: Span,
    /// For how long it has been cheap.
    cheap: Duration,
}

/// What was spent since the last decision.
#[derive(Debug, Default)]
struct Span {
    time: Duration,
    rows: SmallVec<[(Row, f64); 12]>,
}

impl Span {
    fn add(&mut self, row: Row, ms: f64) {
        match self.rows.iter_mut().find(|(other, _)| *other == row) {
            Some((_, sum)) => *sum += ms,
            None => self.rows.push((row, ms)),
        }
    }
}

impl Governor {
    const SPAN: Duration = Duration::from_secs(10);
    /// It has to be this cheap for this long before a step is undone, so that it does not go back
    /// and forth.
    const CHEAP: f64 = 0.6;
    const PATIENCE: Duration = Duration::from_secs(60);
    /// Two steps make a row four times as slow.
    const STEPS: usize = 2;
    /// A row that takes less than this part of the budget would not help.
    const WORTH_IT: f64 = 0.1;

    /// How many times less often the row runs.
    pub(crate) fn times(&self, row: Row) -> u32 {
        match self.count(row) {
            0 => 1,
            1 => 2,
            _ => 4,
        }
    }

    /// Adds what the rows cost in this time, in milliseconds of one processor. `budget` is what they
    /// may cost in a second. `sweep_can_wait`: the list of processes is not at its slowest yet.
    /// `true`: [`Self::times`] is different now.
    pub(crate) fn spend(
        &mut self,
        time: Duration,
        costs: impl IntoIterator<Item = (Row, f64)>,
        budget: f64,
        sweep_can_wait: bool,
    ) -> bool {
        self.span.time = self.span.time.saturating_add(time);
        for (row, ms) in costs {
            self.span.add(row, ms);
        }
        if self.span.time < Self::SPAN {
            return false;
        }
        let span = std::mem::take(&mut self.span);
        let allowed = budget * span.time.as_secs_f64();
        let spent: f64 = span.rows.iter().map(|(_, ms)| ms).sum();
        if spent > allowed {
            self.cheap = Duration::ZERO;
            return self.slow_down(&span, allowed, sweep_can_wait);
        }
        self.cheap = if spent < allowed * Self::CHEAP {
            self.cheap.saturating_add(span.time)
        } else {
            Duration::ZERO
        };
        let enough = self.cheap >= Self::PATIENCE;
        if enough {
            self.cheap = Duration::ZERO;
        }
        enough && self.steps.pop().is_some()
    }

    /// The PC slept. What was spent before that must not be mixed with what comes now.
    pub(crate) fn begin_again(&mut self) {
        self.span = Span::default();
    }

    /// The list of processes is the last choice, because nearly everything else needs it.
    fn slow_down(&mut self, span: &Span, allowed: f64, sweep_can_wait: bool) -> bool {
        let most_expensive = span
            .rows
            .iter()
            .filter(|(row, ms)| *row != Row::Sweep && *ms >= allowed * Self::WORTH_IT)
            .filter(|(row, _)| self.count(*row) < Self::STEPS)
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(row, _)| *row);
        let sweep = || {
            let possible = sweep_can_wait && self.count(Row::Sweep) < Self::STEPS;
            possible.then_some(Row::Sweep)
        };
        let Some(row) = most_expensive.or_else(sweep) else {
            return false;
        };
        self.steps.push(row);
        true
    }

    fn count(&self, row: Row) -> usize {
        self.steps.iter().filter(|step| **step == row).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: f64 = 10.0;

    /// Seconds in which each row costs this much per second, divided by how much slower it runs.
    /// Returns every change with the second in which it came.
    fn run(governor: &mut Governor, seconds: u32, costs: &[(Row, f64)]) -> Vec<(u32, Row, u32)> {
        let mut changes = Vec::new();
        for second in 1..=seconds {
            let before: Vec<u32> = costs.iter().map(|(row, _)| governor.times(*row)).collect();
            let spent = costs.iter().zip(&before);
            let spent = spent.map(|((row, ms), times)| (*row, ms / f64::from(*times)));
            let spent: Vec<_> = spent.collect();
            let changed = governor.spend(Duration::from_secs(1), spent, BUDGET, true);
            let news = costs.iter().zip(&before).filter_map(|((row, _), times)| {
                let now = governor.times(*row);
                (now != *times).then_some((second, *row, now))
            });
            let news: Vec<_> = news.collect();
            assert_eq!(changed, !news.is_empty());
            changes.extend(news);
        }
        changes
    }

    #[test]
    fn the_most_expensive_row_slows_down_first_and_the_sweep_last() {
        let mut governor = Governor::default();
        let costs = [
            (Row::Sweep, 30.0),
            (Row::GpuProcess, 8.0),
            (Row::Fast, 5.0),
            (Row::Net, 0.5),
        ];
        let changes = run(&mut governor, 100, &costs);
        assert_eq!(
            changes,
            [
                (10, Row::GpuProcess, 2),
                (20, Row::Fast, 2),
                (30, Row::GpuProcess, 4),
                (40, Row::Fast, 4),
                // What is left of the others would not help. Now it fits: 7.5 + 2 + 1.25 + 0.5 is
                // still too much, but nothing can wait any longer.
                (50, Row::Sweep, 2),
                (60, Row::Sweep, 4),
            ]
        );
    }

    #[test]
    fn it_recovers_one_step_at_a_time() {
        let mut governor = Governor::default();
        run(&mut governor, 20, &[(Row::Gpu, 30.0), (Row::Net, 11.0)]);
        assert_eq!((governor.times(Row::Gpu), governor.times(Row::Net)), (4, 1));
        let changes = run(&mut governor, 200, &[(Row::Gpu, 1.0), (Row::Net, 1.0)]);
        assert_eq!(changes, [(60, Row::Gpu, 2), (120, Row::Gpu, 1)]);
    }

    #[test]
    fn between_the_two_limits_nothing_changes() {
        let mut governor = Governor::default();
        run(&mut governor, 10, &[(Row::Gpu, 14.0)]);
        // 7 ms are within the budget, but more than 60 % of it.
        assert_eq!(run(&mut governor, 300, &[(Row::Gpu, 14.0)]), []);
        assert_eq!(governor.times(Row::Gpu), 2);
    }

    #[test]
    fn one_expensive_reading_changes_nothing() {
        let mut governor = Governor::default();
        for second in 0..100 {
            let ms = if second % 50 == 7 { 90.0 } else { 1.0 };
            let costs = [(Row::Space, ms)];
            assert!(!governor.spend(Duration::from_secs(1), costs, BUDGET, true));
        }
    }

    #[test]
    fn after_a_sleep_it_begins_with_new_numbers() {
        let mut governor = Governor::default();
        assert_eq!(run(&mut governor, 9, &[(Row::Gpu, 50.0)]), []);
        governor.begin_again();
        assert_eq!(run(&mut governor, 9, &[(Row::Gpu, 50.0)]), []);
        assert_eq!(
            run(&mut governor, 1, &[(Row::Gpu, 50.0)]),
            [(1, Row::Gpu, 2)]
        );
    }

    #[test]
    fn the_sweep_does_not_wait_if_it_is_at_its_slowest() {
        let mut governor = Governor::default();
        for _ in 0..50 {
            let costs = [(Row::Sweep, 50.0)];
            assert!(!governor.spend(Duration::from_secs(1), costs, BUDGET, false));
        }
        assert_eq!(governor.times(Row::Sweep), 1);
    }
}
