//! Decides what the probe does now, and how much it may cost.

use crate::{
    options::Streams,
    sched::Governor,
    shared::{Orders, Situation, Wishes},
};
use smallvec::SmallVec;
use std::{collections::HashMap, time::Duration};
use tasklumen_core::model::{
    Column, ColumnSet, Consumer, Demand, Mono, Needs, Page, PowerMode, Row, SignalId, SignalSet,
    Speed, Surface, Timetable, Why,
    raw::{RawTick, Reading},
};

/// A window may take this long until it says what it shows.
const OPENING: Duration = Duration::from_secs(10);

pub(super) struct Planner {
    pub(super) table: Timetable,
    /// See [`Orders::awake_since`].
    pub(super) awake_since: Mono,
    /// See [`Needs::pending`] and [`Needs::shown`].
    pub(super) pending: SignalSet,
    pub(super) shown: SignalSet,
    /// The first two readings have a table of their own.
    started: bool,
    battery_saver: bool,
    /// Windows does not say how much a process reads and writes, or it says something wrong. The
    /// optional service can find out.
    no_disk_counters: bool,
    logical: u32,
    /// `None`: nothing is too expensive now.
    budget: Option<Budget>,
    /// Each budget has its own. What is too much for the tray can be right for a window, and what
    /// was learned in the tray still counts when the window is gone.
    governors: HashMap<Budget, Governor>,
}

/// What the probe and the rules together may take of the whole processor, in millionths.
type Budget = u32;

impl Planner {
    /// `logical`: how many processors there are.
    pub(super) fn new(orders: &Orders, logical: u32) -> Self {
        Self {
            table: orders.table.clone(),
            awake_since: orders.awake_since,
            pending: SignalSet::EMPTY,
            shown: SignalSet::EMPTY,
            started: false,
            battery_saver: false,
            no_disk_counters: false,
            logical,
            budget: None,
            governors: HashMap::new(),
        }
    }

    /// There are two readings. From now on everything has its usual period.
    pub(super) fn begin(&mut self) {
        self.started = true;
    }

    pub(super) fn slept(&mut self, now: Mono) {
        self.awake_since = now;
        self.table.slept(now);
        for governor in self.governors.values_mut() {
            governor.begin_again();
        }
    }

    /// Remembers what decides the next plan.
    pub(super) fn learn(&mut self, raw: &RawTick) {
        if let Some(Reading { data: Ok(mode), .. }) = raw.power_mode {
            self.battery_saver = mode == PowerMode::Saver;
        }
        if let Some(Reading { data, .. }) = raw.disk_counters
            && data != Err(Why::NotSampledYet)
        {
            self.no_disk_counters = data != Ok(true);
        }
    }

    /// Decides again what everybody has to do. With the same needs, the result is the same.
    pub(super) fn plan(&mut self, now: Mono, wishes: Wishes) -> (Orders, Situation) {
        let Wishes {
            mut demands,
            speed,
            opening,
            settled,
        } = wishes;
        if let Some((consumer, since)) = opening
            && now.since(since) < OPENING
        {
            let window = Demand {
                surface: Surface::Visible,
                ..Demand::none()
            };
            demands.push((consumer, window));
        }
        if self.started {
            let needs = Needs {
                demands: &demands,
                speed,
                battery_saver: self.battery_saver,
                pending: self.pending,
                shown: self.shown,
            };
            self.table.plan(now, &needs);
        }
        let seen: SmallVec<[&Demand; 4]> = demands
            .iter()
            .filter(|(consumer, demand)| is_seen(*consumer, demand))
            .map(|(_, demand)| demand)
            .collect();
        let situation = if settled.is_none() {
            Situation::Starting
        } else if !seen.is_empty() {
            Situation::Visible
        } else if !self.pending.is_empty() {
            Situation::Pending
        } else {
            Situation::Calm
        };
        let pages = unique(seen.iter().map(|demand| demand.page));
        let budget = budget(situation, &pages, speed);
        if self.budget != budget {
            // What it measured so far still counts when it comes back. Otherwise it would never
            // decide anything while a window opens and closes again and again.
            self.budget = budget;
            self.stretch(now);
        }
        let orders = Orders {
            table: self.table.clone(),
            awake_since: self.awake_since,
            pages: pages.into(),
            rows: unique(seen.iter().flat_map(|demand| demand.rows.iter().copied())),
            columns: seen
                .iter()
                .fold(ColumnSet::EMPTY, |all, demand| all.union(demand.columns)),
            streams: self.streams(&seen),
            settled,
        };
        (orders, situation)
    }

    /// What the rows cost in this time, in milliseconds of one processor. If it was too much,
    /// something is read less often from now on.
    pub(super) fn spent(
        &mut self,
        now: Mono,
        time: Duration,
        costs: impl IntoIterator<Item = (Row, f64)>,
    ) {
        let Some(budget) = self.budget else {
            return;
        };
        let ms_per_second = f64::from(budget) * f64::from(self.logical) / 1000.0;
        let mut slower = self.table.clone();
        slower.stretch(now, Row::Sweep, u32::MAX);
        let sweep_can_wait = slower.period(Row::Sweep) != self.table.period(Row::Sweep);
        let changed = self
            .governor()
            .is_some_and(|governor| governor.spend(time, costs, ms_per_second, sweep_can_wait));
        if changed {
            self.stretch(now);
        }
    }

    fn governor(&mut self) -> Option<&mut Governor> {
        Some(self.governors.entry(self.budget?).or_default())
    }

    fn stretch(&mut self, now: Mono) {
        let governor = self.budget.and_then(|budget| self.governors.get(&budget));
        for row in Row::ALL {
            let times = governor.map_or(1, |governor| governor.times(*row));
            self.table.stretch(now, *row, times);
        }
    }

    /// Most of the time nobody needs the service, and then it ends by itself.
    fn streams(&self, seen: &[&Demand]) -> Streams {
        if self.table.period(Row::Service).is_none() {
            return Streams::default();
        }
        let needed = |signal, column| {
            self.pending.contains(signal)
                || (!seen.is_empty() && self.shown.contains(signal))
                || seen.iter().any(|demand| {
                    demand.signals.contains(signal) || demand.columns.contains(column)
                })
        };
        Streams {
            net: needed(SignalId::ProcNet, Column::Network),
            disk: self.no_disk_counters && needed(SignalId::ProcDisk, Column::Disk),
        }
    }
}

/// Whether somebody sees what the consumer shows, or waits for it.
fn is_seen(consumer: Consumer, demand: &Demand) -> bool {
    match consumer {
        Consumer::Window | Consumer::Flyout | Consumer::Widget => {
            demand.surface == Surface::Visible
        }
        Consumer::Cli | Consumer::Mcp => *demand != Demand::none(),
        // It shows nothing. It is told what to fetch.
        Consumer::Service => false,
    }
}

fn budget(situation: Situation, pages: &[Page], speed: Speed) -> Option<Budget> {
    let only_charts = pages
        .iter()
        .all(|page| matches!(page, Page::Performance(_)));
    // Drawing the charts costs more than drawing a list, so less is left for the probe.
    let window: Budget = if only_charts { 1500 } else { 2500 };
    match situation {
        // It is over in a moment.
        Situation::Starting => None,
        // Who chooses this speed agrees to spend more.
        Situation::Visible if speed == Speed::High => Some(window.saturating_mul(2)),
        Situation::Visible => Some(window),
        Situation::Pending => Some(800),
        Situation::Calm => Some(500),
    }
}

/// Each one once, in the order in which they came.
fn unique<T: PartialEq>(all: impl IntoIterator<Item = T>) -> Vec<T> {
    all.into_iter().fold(Vec::new(), |mut found, one| {
        if !found.contains(&one) {
            found.push(one);
        }
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{options::StartInfo, shared::tests::shared};
    use std::sync::Arc;
    use tasklumen_core::model::{PerfView, ProcId};

    const NOW: Mono = Mono(1_000_000);

    /// The start is over.
    fn planner() -> Planner {
        let mut planner = Planner::new(&shared().orders(), 4);
        planner.begin();
        planner
    }

    fn wishes(demands: &[(Consumer, Demand)]) -> Wishes {
        Wishes {
            demands: demands.to_vec(),
            speed: Speed::Normal,
            opening: None,
            settled: Some(Arc::new(StartInfo::default())),
        }
    }

    fn window(page: Page, columns: &[Column]) -> Wishes {
        let demand = Demand {
            surface: Surface::Visible,
            page,
            columns: ColumnSet::of(columns),
            ..Demand::none()
        };
        wishes(&[(Consumer::Window, demand)])
    }

    #[test]
    fn the_service_is_asked_only_for_what_somebody_needs_now() {
        let mut planner = planner();
        let nobody = wishes(&[]);
        let list = window(Page::Processes, &[Column::Network, Column::Disk]);
        let streams = |planner: &mut Planner, wishes: &Wishes| {
            let streams = planner.plan(NOW, wishes.clone()).0.streams;
            (streams.net, streams.disk)
        };
        let found = |planner: &mut Planner, data| {
            planner.learn(&RawTick {
                disk_counters: Some(Reading { at: NOW, data }),
                ..RawTick::default()
            });
        };
        assert_eq!(streams(&mut planner, &nobody), (false, false));
        assert_eq!(streams(&mut planner, &list), (true, false));
        found(&mut planner, Err(Why::NotSampledYet));
        assert_eq!(streams(&mut planner, &list), (true, false));
        found(&mut planner, Ok(false));
        assert_eq!(streams(&mut planner, &list), (true, true));
        assert_eq!(streams(&mut planner, &nobody), (false, false));
        let stands_still = Wishes {
            speed: Speed::Paused,
            ..list.clone()
        };
        assert_eq!(streams(&mut planner, &stands_still), (false, false));
        found(&mut planner, Ok(true));
        assert_eq!(streams(&mut planner, &list), (true, false));

        // A rule needs the name of an app, and then the sentence on the screen shows it.
        let net = SignalSet::of(&[SignalId::ProcNet]);
        (planner.pending, planner.shown) = (net, SignalSet::EMPTY);
        assert_eq!(streams(&mut planner, &nobody), (true, false));
        (planner.pending, planner.shown) = (SignalSet::EMPTY, net);
        assert_eq!(streams(&mut planner, &nobody), (false, false));
        assert_eq!(
            streams(&mut planner, &window(Page::Now, &[])),
            (true, false)
        );
    }

    #[test]
    fn only_who_is_seen_decides_what_is_read() {
        let process = |pid| ProcId { pid, start: 1 };
        let demand = |surface, page, pids: &[u32]| Demand {
            surface,
            page,
            rows: pids.iter().map(|pid| process(*pid)).collect(),
            ..Demand::none()
        };
        let mut wishes = wishes(&[
            (
                Consumer::Window,
                demand(Surface::Minimized, Page::Details, &[1]),
            ),
            (Consumer::Cli, Demand::none()),
        ]);
        let mut planner = planner();
        let (orders, situation) = planner.plan(NOW, wishes.clone());
        assert!(orders.pages.is_empty() && orders.rows.is_empty());
        assert_eq!(situation, Situation::Calm);

        wishes.demands.extend([
            (
                Consumer::Flyout,
                demand(Surface::Visible, Page::Now, &[2, 3]),
            ),
            // It has no surface at all, but somebody waits for what it prints.
            (Consumer::Mcp, demand(Surface::Hidden, Page::Ports, &[3, 4])),
        ]);
        let (orders, situation) = planner.plan(NOW, wishes);
        assert_eq!(orders.pages.as_slice(), [Page::Now, Page::Ports]);
        assert_eq!(orders.rows, [2, 3, 4].map(process));
        assert_eq!(situation, Situation::Visible);
    }

    #[test]
    fn what_is_too_much_for_the_tray_can_be_right_for_a_window() {
        let mut planner = planner();
        let nobody = wishes(&[]);
        let list = window(Page::Processes, &[]);
        let chart = window(Page::Performance(PerfView::Cpu), &[]);
        let quick_chart = Wishes {
            speed: Speed::High,
            ..chart.clone()
        };
        // Ten seconds in which the probe took 8 ms in each of them, on four processors.
        let mut times = |wishes: &Wishes, spend: bool| {
            planner.plan(NOW, wishes.clone());
            if spend {
                let costs = [(Row::Net, 80.0)];
                planner.spent(NOW, Duration::from_secs(10), costs);
            }
            let given = planner.plan(NOW, wishes.clone()).0.table;
            given.stretched(Row::Net)
        };
        assert_eq!(times(&nobody, true), 2);
        assert_eq!(times(&list, true), 1);
        assert_eq!(times(&chart, true), 2);
        assert_eq!(times(&quick_chart, true), 1);
        // Each one remembers what it learned.
        assert_eq!(times(&nobody, false), 2);
        assert_eq!(times(&list, false), 1);
        assert_eq!(times(&chart, false), 2);
    }

    #[test]
    fn a_window_that_comes_and_goes_does_not_hide_what_the_tray_costs() {
        let mut planner = planner();
        let nobody = wishes(&[]);
        let list = window(Page::Processes, &[]);
        for second in 0..20 {
            let wishes = if second % 10 == 9 { &list } else { &nobody };
            planner.plan(NOW, wishes.clone());
            planner.spent(NOW, Duration::from_secs(1), [(Row::Net, 100.0)]);
        }
        let table = planner.plan(NOW, nobody).0.table;
        assert_eq!(table.stretched(Row::Net), 2);
    }
}
