//! The counters of the probe, as one subscriber sees them.

use crate::os::later;
use crate::probe::Reading;
use std::collections::HashMap;
use std::time::Duration;
use tasklumen_ipc::bounded::BVec;
use tasklumen_ipc::ids::{Mono, ProcId};
use tasklumen_ipc::msg::{ExtraProc, ExtraSample, INTERVAL_MS, Streams};

/// How many processes one sample can hold.
const MAX_PROCESSES: usize = 8192;

/// One counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Counter {
    /// Since the subscription began, or since the counter appeared. It never goes back.
    total: u64,
    /// What the probe said the last time.
    last: u64,
}

type Counters = [Option<Counter>; 4];

#[derive(Debug)]
pub(crate) struct Subscription {
    pub(crate) streams: Streams,
    interval: Duration,
    /// When the next sample is wanted.
    pub(crate) due: Mono,
    /// `None`: nothing has been read yet. It only holds processes of the last reading, so it does
    /// not grow.
    known: Option<HashMap<ProcId, Counters>>,
}

impl Subscription {
    pub(crate) fn new(streams: Streams, interval_ms: u16, now: Mono) -> Self {
        let interval = interval_ms.clamp(*INTERVAL_MS.start(), *INTERVAL_MS.end());
        Self {
            streams,
            interval: Duration::from_millis(interval.into()),
            due: now,
            known: None,
        }
    }

    /// The sample for this subscriber, if it is time for one.
    pub(crate) fn sample(&mut self, now: Mono, reading: &Reading) -> Option<ExtraSample> {
        if now < self.due {
            return None;
        }
        self.due = self.next_due(now);
        let before = self.known.as_ref();
        let has_net = self.streams.contains(Streams::NET) && !lost_too_much(reading);
        let has_disk = self.streams.contains(Streams::DISK);

        let mut known = HashMap::with_capacity(reading.processes.len());
        let mut processes = Vec::with_capacity(reading.processes.len());
        for process in &reading.processes {
            let old = before.and_then(|before| before.get(&process.id));
            let values = values(process);
            let mut counters: Counters = [None; 4];
            let mut shown = [None; 4];
            let mut has_moved = false;
            for (index, (counter, shown)) in counters.iter_mut().zip(&mut shown).enumerate() {
                let old = old.map(|old| old.get(index).copied().flatten());
                let Some(value) = values.get(index).copied().flatten() else {
                    // It can come back. Then it goes on from here.
                    *counter = old.flatten();
                    continue;
                };
                let total = match old {
                    // A process that is new has counted only since it began.
                    None if before.is_some() => value,
                    None | Some(None) => 0,
                    Some(Some(old)) => {
                        let more = value.saturating_sub(old.last);
                        old.total.saturating_add(more)
                    }
                };
                *counter = Some(Counter { total, last: value });
                let last = old.flatten().map(|old| old.last);
                has_moved |= last != Some(value);
                // It has begun anew. What was lost is not known, so this time there is no number.
                let goes_back = last > Some(value);
                let is_wanted = if index < 2 { has_net } else { has_disk };
                if is_wanted && !goes_back {
                    *shown = Some(total);
                }
            }
            known.insert(process.id, counters);
            let [net_rx, net_tx, disk_read, disk_write] = shown;
            let process = ExtraProc {
                id: process.id,
                net_rx,
                net_tx,
                disk_read,
                disk_write,
            };
            processes.push((has_moved, process));
        }
        // There is always a process. Without any, the reading has failed, and the next one goes on
        // from the one before.
        if !known.is_empty() {
            self.known = Some(known);
        }
        if processes.len() > MAX_PROCESSES {
            processes.sort_by_key(|(has_moved, _)| !has_moved);
        }
        Some(ExtraSample {
            at: reading.at,
            streams: self.streams,
            procs: BVec::<_, MAX_PROCESSES>::first_of(
                processes.into_iter().map(|(_, process)| process),
            ),
            lost_events: reading.lost_events,
        })
    }

    /// Keeps the rhythm, and leaves out what was missed while the PC slept.
    fn next_due(&self, now: Mono) -> Mono {
        let next = later(self.due, self.interval);
        if next > now {
            next
        } else {
            later(now, self.interval)
        }
    }
}

fn values(process: &ExtraProc) -> [Option<u64>; 4] {
    [
        process.net_rx,
        process.net_tx,
        process.disk_read,
        process.disk_write,
    ]
}

/// More than one event in a hundred. Then the sums are too wrong to show.
fn lost_too_much(reading: &Reading) -> bool {
    let lost = u64::from(reading.lost_events);
    lost.saturating_mul(100) > reading.events.saturating_add(lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Streams = Streams::all();

    fn id(pid: u32) -> ProcId {
        ProcId { pid, start: 1 }
    }

    fn process(pid: u32, values: [Option<u64>; 4]) -> ExtraProc {
        let [net_rx, net_tx, disk_read, disk_write] = values;
        ExtraProc {
            id: id(pid),
            net_rx,
            net_tx,
            disk_read,
            disk_write,
        }
    }

    fn reading(at: u64, processes: Vec<ExtraProc>) -> Reading {
        Reading {
            at: Mono(at),
            processes,
            events: 1000,
            lost_events: 0,
        }
    }

    fn shown(sample: &ExtraSample) -> Vec<(u32, [Option<u64>; 4])> {
        let procs = sample.procs.iter();
        procs.map(|proc| (proc.id.pid, values(proc))).collect()
    }

    #[test]
    fn counters_begin_with_the_subscription() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(0));
        let first = reading(0, vec![process(8, [Some(500), Some(50), Some(9), None])]);
        let first = subscription.sample(first.at, &first).unwrap();
        assert_eq!(shown(&first), [(8, [Some(0), Some(0), Some(0), None])]);

        let second = reading(
            1000,
            vec![
                // The last counter was not there before, so nobody knows what was before it.
                process(8, [Some(700), Some(50), Some(9), Some(40)]),
                // This one has begun since, so all of it counts.
                process(12, [Some(30), None, Some(1), Some(2)]),
            ],
        );
        let second = subscription.sample(second.at, &second).unwrap();
        let expected = [
            (8, [Some(200), Some(0), Some(0), Some(0)]),
            (12, [Some(30), None, Some(1), Some(2)]),
        ];
        assert_eq!(shown(&second), expected);

        assert_eq!(subscription.known.unwrap().len(), 2);
    }

    #[test]
    fn the_sum_of_a_counter_never_goes_back() {
        for (received, expected) in [
            // It begins anew.
            (
                [Some(1000), Some(1200), Some(3), Some(13)],
                [Some(0), Some(200), None, Some(210)],
            ),
            // It is not there for a while, and then it goes on.
            (
                [Some(1000), Some(1200), None, Some(1250)],
                [Some(0), Some(200), None, Some(250)],
            ),
            (
                [None, Some(1200), Some(1250), None],
                [None, Some(0), Some(50), None],
            ),
        ] {
            let mut subscription = Subscription::new(ALL, 1000, Mono(0));
            let totals = (0..).zip(received).map(|(second, received)| {
                let now = second * 1000;
                let reading = reading(now, vec![process(8, [received, None, None, None])]);
                let sample = subscription.sample(reading.at, &reading).unwrap();
                sample.procs[0].net_rx
            });
            assert_eq!(totals.collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn a_reading_that_has_failed_changes_nothing() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(0));
        let mut read = |second: u64, received: Option<u64>| {
            let process = received.map(|received| process(8, [Some(received), None, None, None]));
            let reading = reading(second * 1000, process.into_iter().collect());
            let sample = subscription.sample(reading.at, &reading).unwrap();
            sample.procs.first().map(|process| process.net_rx)
        };
        let readings = [None, Some(1000), None, Some(1200)];
        let totals = (0..).zip(readings).map(|(second, one)| read(second, one));
        let expected = [None, Some(Some(0)), None, Some(Some(200))];
        assert_eq!(totals.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_process_that_has_ended_is_forgotten() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(0));
        for (now, pids) in [(0, 0..100), (1000, 100..103)] {
            let processes = pids.map(|pid| process(pid, [Some(1); 4])).collect();
            subscription
                .sample(Mono(now), &reading(now, processes))
                .unwrap();
        }
        assert_eq!(subscription.known.unwrap().len(), 3);
    }

    #[test]
    fn only_what_was_asked_for_is_told() {
        let mut subscription = Subscription::new(Streams::DISK, 1000, Mono(0));
        let first = reading(0, vec![process(8, [Some(1); 4])]);
        let sample = subscription.sample(first.at, &first).unwrap();
        assert_eq!(sample.streams, Streams::DISK);
        assert_eq!(shown(&sample), [(8, [None, None, Some(0), Some(0)])]);
    }

    #[test]
    fn network_counters_with_too_many_gaps_are_missing() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(0));
        let lost = |at, lost_events| Reading {
            lost_events,
            events: 990,
            ..reading(at, vec![process(8, [Some(5); 4])])
        };
        let sample = subscription.sample(Mono(0), &lost(0, 10)).unwrap();
        assert_eq!(shown(&sample), [(8, [Some(0); 4])]);
        let sample = subscription.sample(Mono(1000), &lost(1000, 11)).unwrap();
        assert_eq!(shown(&sample), [(8, [None, None, Some(0), Some(0)])]);
        assert_eq!(sample.lost_events, 11);
        // Only the sample with the gaps has none.
        let sample = subscription.sample(Mono(2000), &lost(2000, 0)).unwrap();
        assert_eq!(shown(&sample), [(8, [Some(0); 4])]);
    }

    #[test]
    fn samples_keep_their_rhythm() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(100));
        let mut times = Vec::new();
        for at in [100, 600, 1099, 1105, 1700, 2100, 9000, 9999, 10_000] {
            if subscription
                .sample(Mono(at), &reading(at, vec![]))
                .is_some()
            {
                times.push(at);
            }
        }
        // After the long pause it does not try to catch up.
        assert_eq!(times, [100, 1105, 2100, 9000, 10_000]);
        // Nobody can make us work without a pause, or wait for an hour.
        let quick = Subscription::new(ALL, 0, Mono(0));
        assert_eq!(quick.interval, Duration::from_millis(500));
        let slow = Subscription::new(ALL, u16::MAX, Mono(0));
        assert_eq!(slow.interval, Duration::from_secs(10));
    }

    #[test]
    fn if_there_are_too_many_the_busy_ones_come_first() {
        let mut subscription = Subscription::new(ALL, 1000, Mono(0));
        let count = u32::try_from(MAX_PROCESSES).unwrap() + 10;
        let many = |busy: u64| {
            let idle = (0..count).map(|pid| process(pid, [Some(1); 4]));
            let mut all: Vec<_> = idle.collect();
            let last = all.last_mut().unwrap();
            last.disk_read = Some(busy);
            all
        };
        subscription.sample(Mono(0), &reading(0, many(1))).unwrap();
        let sample = subscription
            .sample(Mono(1000), &reading(1000, many(2)))
            .unwrap();
        assert_eq!(sample.procs.len(), MAX_PROCESSES);
        assert_eq!(sample.procs[0].id, id(count - 1));
        assert_eq!(sample.procs[0].disk_read, Some(1));
    }
}
