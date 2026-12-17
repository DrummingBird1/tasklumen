//! What Windows wrote into its event log, and what the collectors say about themselves.

use super::{NOT_YET, held::Moment};
use crate::model::{CollectorCost, Mono, SelfCost, Sig, SignalId, SysEvent, Why, raw::RawTick};
use std::time::Duration;

#[derive(Debug)]
pub(super) struct Reports {
    /// The oldest first.
    events: Vec<SysEvent>,
    /// Whether the log with these events can be read.
    logs: Vec<(SignalId, Sig<()>)>,
    costs: Vec<CollectorCost>,
}

impl Reports {
    pub(super) fn new() -> Self {
        let unknown = |id: &SignalId| (*id, Sig::Unavailable(NOT_YET));
        Self {
            events: Vec::new(),
            logs: SignalId::EVENTS.iter().map(unknown).collect(),
            costs: Vec::new(),
        }
    }

    pub(super) fn take(&mut self, raw: &RawTick, moment: Moment<'_>, last_start: Sig<Mono>) {
        for (id, is_open) in &raw.event_sources {
            if let Some(log) = self.logs.iter_mut().find(|log| log.0 == *id) {
                log.1 = *is_open;
            }
        }
        for new in &raw.health {
            let key = |cost: &CollectorCost| (cost.collector, cost.device);
            match self.costs.binary_search_by_key(&key(new), key) {
                Ok(place) => self.costs[place] = *new,
                Err(place) => self.costs.insert(place, *new),
            }
        }
        if !raw.events.is_empty() {
            self.events.extend(&raw.events);
            let key = |event: &SysEvent| {
                (
                    event.at,
                    event.unix_s,
                    event.signal,
                    event.event_id,
                    event.link,
                )
            };
            self.events.sort_by_key(key);
            // A log that was opened again starts with what it has already said.
            self.events.dedup();
        }
        self.events
            .retain(|event| counts(event, moment.now, last_start));
    }

    pub(super) fn events(&self) -> Vec<SysEvent> {
        self.events.clone()
    }

    pub(super) fn closed_events(&self) -> Vec<(SignalId, Why)> {
        let closed = self
            .logs
            .iter()
            .filter_map(|(id, log)| Some((*id, log.why()?)));
        closed.collect()
    }

    pub(super) fn self_cost(&self) -> SelfCost {
        SelfCost {
            collectors: self.costs.clone(),
        }
    }
}

/// Whether the rules still look back as far as this event. A scan can take many hours, and it goes
/// on after a new start. Everything else is over then.
fn counts(event: &SysEvent, now: Mono, last_start: Sig<Mono>) -> bool {
    const HOUR: Duration = Duration::from_secs(3600);
    let age = now.since(event.at);
    if event.signal == SignalId::EvDefender {
        return age <= 24 * HOUR;
    }
    age <= 2 * HOUR && last_start.value().is_none_or(|start| event.at >= *start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Collector, CollectorState, Timetable};

    const HOUR: u64 = 3_600_000;

    fn event(signal: SignalId, event_id: u16, at: u64) -> SysEvent {
        SysEvent {
            signal,
            event_id,
            at: Mono(at),
            unix_s: 0,
            link: None,
        }
    }

    fn take(reports: &mut Reports, now: u64, last_start: Sig<Mono>, events: &[SysEvent]) {
        let table = Timetable::idle(Mono(0));
        let moment = Moment {
            now: Mono(now),
            filetime: 0,
            table: &table,
        };
        let raw = RawTick {
            events: events.to_vec(),
            ..Default::default()
        };
        reports.take(&raw, moment, last_start);
    }

    fn ids(reports: &Reports) -> Vec<u16> {
        reports
            .events()
            .iter()
            .map(|event| event.event_id)
            .collect()
    }

    #[test]
    fn events_are_kept_in_order_and_as_long_as_the_rules_look_back() {
        let mut reports = Reports::new();
        let update = event(SignalId::EvUpdate, 43, 30 * HOUR);
        let scan = event(SignalId::EvDefender, 1000, 29 * HOUR);
        let unknown = Sig::Unavailable(NOT_YET);
        take(&mut reports, 31 * HOUR, unknown, &[update, scan]);
        assert_eq!(ids(&reports), [1000, 43]);
        // The log was opened again.
        take(&mut reports, 32 * HOUR, unknown, &[update]);
        assert_eq!(ids(&reports), [1000, 43]);
        take(&mut reports, 32 * HOUR + 1, unknown, &[]);
        assert_eq!(ids(&reports), [1000]);
        take(&mut reports, 53 * HOUR + 1, unknown, &[]);
        assert_eq!(ids(&reports), [0_u16; 0]);
    }

    #[test]
    fn a_new_start_ends_updates_but_not_scans() {
        let mut reports = Reports::new();
        let events = [
            event(SignalId::EvUpdate, 43, 10 * HOUR),
            event(SignalId::EvDefender, 1000, 10 * HOUR),
            event(SignalId::EvUpdate, 19, 11 * HOUR),
        ];
        let start = Sig::Value(Mono(11 * HOUR));
        take(&mut reports, 11 * HOUR + 1, start, &events);
        assert_eq!(ids(&reports), [1000, 19]);
    }

    #[test]
    fn a_log_is_closed_until_somebody_says_that_it_is_open() {
        let mut reports = Reports::new();
        let table = Timetable::idle(Mono(0));
        let moment = Moment {
            now: Mono(1),
            filetime: 0,
            table: &table,
        };
        let all = reports.closed_events();
        assert_eq!(all.len(), SignalId::EVENTS.len());
        let cost = |collector, stretched| CollectorCost {
            collector,
            device: None,
            cost_ms: Sig::Value(1.),
            stretched,
            state: CollectorState::Working,
            error: None,
        };
        let mut raw = RawTick {
            event_sources: vec![
                (SignalId::EvDefender, Sig::Unavailable(Why::AccessDenied)),
                (SignalId::EvUpdate, Sig::Value(())),
            ],
            health: vec![cost(Collector::Gpu, 1), cost(Collector::Cpu, 1)],
            ..Default::default()
        };
        reports.take(&raw, moment, Sig::Unavailable(NOT_YET));
        let closed = reports.closed_events();
        assert_eq!(closed.len(), all.len() - 1);
        assert!(closed.contains(&(SignalId::EvDefender, Why::AccessDenied)));
        raw.health = vec![cost(Collector::Gpu, 4)];
        reports.take(&raw, moment, Sig::Unavailable(NOT_YET));
        let costs = reports.self_cost().collectors;
        assert_eq!(costs, [cost(Collector::Cpu, 1), cost(Collector::Gpu, 4)]);
    }
}
