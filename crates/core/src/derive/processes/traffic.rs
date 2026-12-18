//! What only the optional service can count for each process: the network, and the disks on a
//! version of Windows whose own counters are wrong.

use super::super::{
    NOT_YET,
    counters::rates,
    held::{Held, Moment},
};
use crate::model::{
    Cadence, Mono, ProcId, Row, ServiceLink, Sig, Why,
    raw::{RawExtra, RawExtraProc, RawTick},
};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) struct Traffic {
    link: ServiceLink,
    net: Stream,
    disk: Stream,
}

impl Traffic {
    pub(super) fn new() -> Self {
        Self {
            link: ServiceLink::NotInstalled,
            net: Stream::new(),
            disk: Stream::new(),
        }
    }

    pub(super) fn slept(&mut self) {
        self.net.read = None;
        self.disk.read = None;
    }

    pub(super) fn take(&mut self, raw: &RawTick) {
        if let Some(link) = raw.service {
            self.link = link;
            if link != ServiceLink::Connected {
                // The next connection counts from 0 again.
                self.slept();
            }
        }
        if let Some(extra) = &raw.extra {
            let data = extra.data.as_ref().map_err(|why| *why);
            self.net
                .take(extra.at, data, |proc| [proc.net_rx, proc.net_tx]);
            self.disk
                .take(extra.at, data, |proc| [proc.disk_read, proc.disk_write]);
        }
    }

    pub(super) fn forget(&mut self, ended: &[ProcId]) {
        for id in ended {
            self.net.totals.remove(id);
            self.disk.totals.remove(id);
        }
    }

    pub(super) fn link(&self) -> ServiceLink {
        self.link
    }

    /// Bytes received and sent per second, for each process.
    pub(super) fn net(&self, moment: Moment<'_>) -> Flow<'_> {
        self.flow(&self.net, moment)
    }

    /// Bytes read and written per second, for each process.
    pub(super) fn disk(&self, moment: Moment<'_>) -> Flow<'_> {
        self.flow(&self.disk, moment)
    }

    fn flow<'a>(&self, stream: &'a Stream, moment: Moment<'_>) -> Flow<'a> {
        let is_connected = self.link == ServiceLink::Connected;
        Flow {
            at: stream.rates.at(),
            rates: match self.link {
                ServiceLink::Connected => stream.rates.current(moment),
                ServiceLink::NotNeeded => Sig::Unavailable(NOT_YET),
                ServiceLink::NotInstalled | ServiceLink::Failed => {
                    Sig::Unavailable(Why::NeedsService)
                }
            },
            cadence: stream.rates.cadence(moment).filter(|_| is_connected),
        }
    }
}

/// One kind of traffic of all processes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Flow<'a> {
    at: Option<Mono>,
    rates: Sig<&'a HashMap<ProcId, [f32; 2]>>,
    pub(super) cadence: Option<Cadence>,
}

impl Flow<'_> {
    /// `first` is when the process was first seen.
    pub(super) fn of(&self, id: ProcId, first: Mono) -> Sig<[f32; 2]> {
        self.rates.and_then(|rates| match rates.get(&id) {
            Some(rates) => Sig::Value(*rates),
            // The service leaves out who has no traffic. That says something only about a process
            // that was there already.
            None if self.at.is_some_and(|at| first <= at) => Sig::Value([0.; 2]),
            None => Sig::Unavailable(NOT_YET),
        })
    }
}

#[derive(Debug)]
struct Stream {
    /// When the totals were read. `None`: the next reading is the first one again.
    read: Option<Mono>,
    /// All bytes so far.
    totals: HashMap<ProcId, [u64; 2]>,
    rates: Held<HashMap<ProcId, [f32; 2]>>,
}

impl Stream {
    fn new() -> Self {
        Self {
            read: None,
            totals: HashMap::new(),
            rates: Held::new(Row::Service),
        }
    }

    fn take(
        &mut self,
        at: Mono,
        data: Result<&RawExtra, Why>,
        bytes: fn(&RawExtraProc) -> [Option<u64>; 2],
    ) {
        let rates = data.and_then(|extra| {
            if extra.procs.is_empty() {
                return Err(NOT_YET);
            }
            let counted = extra.procs.iter().filter_map(|proc| match bytes(proc) {
                [Some(one), Some(other)] => Some((proc.id, [one, other])),
                _ => None,
            });
            let now: HashMap<_, _> = counted.collect();
            if now.is_empty() {
                return Err(Why::SourceFailed);
            }
            self.compare(at, now).ok_or(NOT_YET)
        });
        self.rates.keep(at, rates);
    }

    /// `None` if there is nothing to compare with.
    fn compare(
        &mut self,
        at: Mono,
        now: HashMap<ProcId, [u64; 2]>,
    ) -> Option<HashMap<ProcId, [f32; 2]>> {
        let wall = self.read.replace(at).map(|read| at.since(read));
        let rate = |(id, now): (&ProcId, &[u64; 2])| {
            // Who was left out until now had no traffic until now.
            let before = self.totals.get(id).copied().unwrap_or([0; 2]);
            Some((*id, rates(*now, before, wall?).into_value()?))
        };
        let rates: Option<_> = now.iter().map(rate).collect();
        if rates.is_none() {
            // The service began to count again, so all totals from before are void.
            self.totals.clear();
        }
        self.totals.extend(now);
        rates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pace, Timetable, raw::Reading};
    use std::time::Duration;

    const ONE: ProcId = ProcId { pid: 8, start: 1 };
    const OTHER: ProcId = ProcId { pid: 12, start: 2 };

    fn proc(id: ProcId, net: Option<u64>, disk: Option<u64>) -> RawExtraProc {
        RawExtraProc {
            id,
            net_rx: net,
            net_tx: net.map(|_| 0),
            disk_read: disk,
            disk_write: disk.map(|_| 0),
        }
    }

    fn read(traffic: &mut Traffic, second: u64, procs: Vec<RawExtraProc>) {
        traffic.take(&RawTick {
            extra: Some(Reading {
                at: Mono(second * 1000),
                data: Ok(RawExtra {
                    procs,
                    lost_events: 0,
                }),
            }),
            service: Some(ServiceLink::Connected),
            ..Default::default()
        });
    }

    /// Bytes received per second by the two processes, which are older than the service.
    fn net(traffic: &Traffic, second: u64) -> [Sig<f32>; 2] {
        let mut table = Timetable::idle(Mono(0));
        table.set(Mono(0), Row::Service, Pace::Every(Duration::from_secs(1)));
        let moment = Moment {
            now: Mono(second * 1000),
            filetime: 0,
            table: &table,
        };
        let flow = traffic.net(moment);
        [ONE, OTHER].map(|id| flow.of(id, Mono(0)).map(|[rx, _]| rx))
    }

    #[test]
    fn who_is_left_out_has_no_traffic_and_nothing_gets_lost() {
        let mut traffic = Traffic::new();
        read(&mut traffic, 1, vec![proc(ONE, Some(5000), None)]);
        assert_eq!(net(&traffic, 1), [Sig::Unavailable(NOT_YET); 2]);
        read(&mut traffic, 2, vec![proc(ONE, Some(5100), None)]);
        assert_eq!(net(&traffic, 2), [Sig::Value(100.), Sig::Value(0.)]);
        read(&mut traffic, 3, vec![proc(OTHER, Some(70), None)]);
        assert_eq!(net(&traffic, 3), [Sig::Value(0.), Sig::Value(70.)]);
        read(&mut traffic, 4, vec![proc(ONE, Some(5130), None)]);
        assert_eq!(net(&traffic, 4), [Sig::Value(30.), Sig::Value(0.)]);
    }

    #[test]
    fn a_service_that_counts_again_from_0_gives_no_huge_rate() {
        let mut traffic = Traffic::new();
        let both = |one, other| vec![proc(ONE, Some(one), None), proc(OTHER, Some(other), None)];
        read(&mut traffic, 1, both(5000, 9000));
        // One of them already has more than before.
        read(&mut traffic, 2, both(6000, 10));
        assert_eq!(net(&traffic, 2), [Sig::Unavailable(NOT_YET); 2]);
        read(&mut traffic, 3, both(6001, 12));
        assert_eq!(net(&traffic, 3), [Sig::Value(1.), Sig::Value(2.)]);
    }

    #[test]
    fn a_stream_that_is_not_counted_is_no_stream_without_traffic() {
        let mut traffic = Traffic::new();
        assert_eq!(net(&traffic, 0)[0].why(), Some(Why::NeedsService));
        for second in 1..4 {
            read(
                &mut traffic,
                second,
                vec![proc(ONE, None, Some(second * 7))],
            );
        }
        assert_eq!(net(&traffic, 3), [Sig::Unavailable(Why::SourceFailed); 2]);
        read(&mut traffic, 4, Vec::new());
        assert_eq!(net(&traffic, 4), [Sig::Unavailable(NOT_YET); 2]);
        // Nothing came for more than three periods.
        assert_eq!(net(&traffic, 8), [Sig::Unavailable(Why::SourceFailed); 2]);
    }

    #[test]
    fn a_new_connection_is_not_compared_with_the_old_one() {
        let mut traffic = Traffic::new();
        read(&mut traffic, 1, vec![proc(ONE, Some(10), None)]);
        traffic.take(&RawTick {
            service: Some(ServiceLink::Failed),
            ..Default::default()
        });
        assert_eq!(net(&traffic, 2)[0].why(), Some(Why::NeedsService));
        read(&mut traffic, 600, vec![proc(ONE, Some(7_000_000), None)]);
        assert_eq!(net(&traffic, 600)[0], Sig::Unavailable(NOT_YET));
        read(&mut traffic, 601, vec![proc(ONE, Some(7_000_005), None)]);
        assert_eq!(net(&traffic, 601)[0], Sig::Value(5.));
    }
}
