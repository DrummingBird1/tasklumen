//! Network adapters, TCP, and the way to the internet.

use super::{
    NOT_YET,
    counters::{Before, rates},
    held::{Held, Moment, Shared},
};
use crate::model::{
    NetSample, NicId, NicSample, Row, Sec, Sig, TcpSample, Why,
    raw::{RawNic, RawTcp, RawTick},
};
use std::{sync::Arc, time::Duration};

#[derive(Debug)]
pub(super) struct Network {
    adapters_before: Before<Vec<RawNic>>,
    adapters: Held<Arc<Vec<NicSample>>>,
    tcp_before: Before<RawTcp>,
    tcp: Held<Sig<TcpSample>>,
    route: Held<Option<NicId>>,
    online: Held<bool>,
    metered: Held<bool>,
    sample: Shared<NetSample>,
}

impl Network {
    pub(super) fn new() -> Self {
        Self {
            adapters_before: Before::default(),
            adapters: Held::new(Row::Net),
            tcp_before: Before::default(),
            tcp: Held::new(Row::Net),
            route: Held::new(Row::Push),
            online: Held::new(Row::Push),
            metered: Held::new(Row::Push),
            sample: Shared::default(),
        }
    }

    pub(super) fn slept(&mut self) {
        self.adapters_before.forget();
        self.tcp_before.forget();
    }

    pub(super) fn take(&mut self, raw: &RawTick) {
        if let Some(adapters) = &raw.nics {
            let samples = adapters.data.as_ref().map_err(|why| *why).map(|now| {
                let before = self.adapters_before.replace(adapters.at, now.clone());
                let sample = |nic| nic_sample(nic, before.as_ref());
                let mut samples: Vec<_> = now.iter().map(sample).collect();
                samples.sort_by_key(|nic| nic.id);
                samples
            });
            self.adapters.share(adapters.at, samples);
        }
        if let Some(tcp) = &raw.tcp {
            let sample = tcp
                .data
                .map(|now| match self.tcp_before.replace(tcp.at, now) {
                    Some((before, wall)) => tcp_sample(now, before, wall),
                    None => Sig::Unavailable(NOT_YET),
                });
            self.tcp.keep(tcp.at, sample);
        }
        self.route.keep_new(&raw.route);
        self.online.keep_new(&raw.online);
        self.metered.keep_new(&raw.metered);
    }

    pub(super) fn adapters(&self, moment: Moment<'_>) -> Sec<Vec<NicSample>> {
        self.adapters.section(moment)
    }

    pub(super) fn net(&mut self, moment: Moment<'_>) -> Sec<NetSample> {
        let told = self.route.at().max(self.online.at()).max(self.metered.at());
        let Some(at) = self.tcp.at().or(told) else {
            return Sec::missing(moment.now, NOT_YET);
        };
        let sample = NetSample {
            default_if: self.route.current(moment).map(|route| *route),
            online: self.online.current(moment).map(|online| *online),
            metered: self.metered.current(moment).map(|metered| *metered),
            tcp: self.tcp.current(moment).and_then(|tcp| *tcp),
        };
        self.sample.section(at, Sig::Value(sample))
    }
}

fn nic_sample(now: &RawNic, before: Option<&(Vec<RawNic>, Duration)>) -> NicSample {
    let flow = before.and_then(|(nics, wall)| {
        let before = nics.iter().find(|nic| nic.id == now.id)?;
        Some(rates([now.rx, now.tx], [before.rx, before.tx], *wall))
    });
    let flow = flow.unwrap_or(Sig::Unavailable(NOT_YET));
    NicSample {
        id: now.id,
        rx: flow.and_then(|[rx, _]| fits(rx, now.link.map(|link| link.rx))),
        tx: flow.and_then(|[_, tx]| fits(tx, now.link.map(|link| link.tx))),
        link: now.link,
    }
}

/// Some drivers count wrong when a connection comes back. Nothing is far faster than its cable.
fn fits(bytes: f32, link: Sig<u64>) -> Sig<f32> {
    const FAR_FASTER: f64 = 10.;
    let bits = f64::from(bytes) * 8.;
    match link {
        Sig::Value(link) if link > 0 && bits > link as f64 * FAR_FASTER => {
            Sig::Unavailable(Why::SourceFailed)
        }
        _ => Sig::Value(bytes),
    }
}

fn tcp_sample(now: RawTcp, before: RawTcp, wall: Duration) -> Sig<TcpSample> {
    let counters =
        |RawTcp { v4, v6 }: RawTcp| [v4.sent, v6.sent, v4.resent.into(), v6.resent.into()];
    let rates = rates(counters(now), counters(before), wall);
    rates.map(|[v4, v6, v4_again, v6_again]| TcpSample {
        sent: v4 + v6,
        resent: v4_again + v6_again,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LinkSpeed, raw::RawSegments};

    const SECOND: Duration = Duration::from_secs(1);

    fn nic(id: u64, rx: u64, tx: u64) -> RawNic {
        let link = LinkSpeed {
            rx: 100_000_000,
            tx: 0,
        };
        RawNic {
            id: NicId(id),
            rx,
            tx,
            link: Sig::Value(link),
        }
    }

    #[test]
    fn each_adapter_is_compared_with_itself() {
        let before = (vec![nic(2, 5000, 0), nic(1, 0, 0)], SECOND * 2);
        let sample = nic_sample(&nic(2, 6000, 400), Some(&before));
        assert_eq!((sample.rx, sample.tx), (Sig::Value(500.), Sig::Value(200.)));
        // This one was plugged in just now.
        let new = nic_sample(&nic(3, 6000, 400), Some(&before));
        assert_eq!(new.rx, Sig::Unavailable(NOT_YET));
    }

    #[test]
    fn a_jump_that_no_cable_allows_is_no_traffic() {
        let before = (vec![nic(1, 0, 0)], SECOND);
        // 100 Mbit/s are 12.5 million bytes. A short peak above that can be a matter of time.
        let peak = nic_sample(&nic(1, 14_000_000, 0), Some(&before));
        assert_eq!(peak.rx, Sig::Value(14_000_000.));
        let jump = nic_sample(&nic(1, 4_000_000_000, 4_000_000_000), Some(&before));
        assert_eq!(jump.rx, Sig::Unavailable(Why::SourceFailed));
        // The adapter does not say how fast it sends.
        assert_eq!(jump.tx, Sig::Value(4_000_000_000.));
    }

    #[test]
    fn both_kinds_of_tcp_count() {
        let tcp = |sent: u64, resent: u32| RawTcp {
            v4: RawSegments { sent, resent },
            v6: RawSegments {
                sent: sent * 2,
                resent: 0,
            },
        };
        let sample = tcp_sample(tcp(150, 12), tcp(100, 2), SECOND);
        let expected = TcpSample {
            sent: 150.,
            resent: 10.,
        };
        assert_eq!(sample, Sig::Value(expected));
        let wrapped = tcp_sample(tcp(150, 1), tcp(100, u32::MAX), SECOND);
        assert_eq!(wrapped, Sig::Unavailable(NOT_YET));
    }
}
