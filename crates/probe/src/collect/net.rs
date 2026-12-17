//! Network adapters, TCP, and the way to the internet.
//!
//! The thread that asks drivers reads the adapters and finds the one that leads to the internet. A
//! service of Windows knows the rest, and its answer can take long. So that is for the thread that
//! may wait, which has COM ready.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    rounds::Turn,
    shared::{Change, Role, Shared},
    win::{
        NetworkReports,
        net::{self, Interface},
    },
};
use std::{sync::Arc, time::Duration};
use tasklumen_core::model::{
    Collector, LinkSpeed, NicId, NicInfo, NicKind, Row, Sig, SignalId, SignalSet, Why,
    raw::{RawNic, RawTcp, RawTick},
};
use windows::Win32::NetworkManagement::IpHelper::{
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_WWANPP, IF_TYPE_WWANPP2,
};

/// The names of the adapters go to [`crate::shared::Shared::change_statics`].
pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Network,
    role: Role::Device,
    rows: &[Row::Net, Row::Push],
    signals: SignalSet::of(&[
        SignalId::NicRx,
        SignalId::NicTx,
        SignalId::NicLink,
        SignalId::NicDefault,
        SignalId::TcpSent,
        SignalId::TcpResent,
    ]),
    changes: &[Change::Network],
    early: false,
    on_bell: false,
    make: &|| Box::<Network>::default(),
};

pub(crate) const INTERNET: Entry = Entry {
    collector: Collector::Internet,
    role: Role::Worker,
    rows: &[Row::Push],
    signals: SignalSet::of(&[SignalId::NetOnline, SignalId::NetMetered]),
    changes: &[Change::Internet],
    early: false,
    on_bell: false,
    make: &|| Box::<Internet>::default(),
};

const ADAPTERS: Source = Source::part(Collector::Network, 1);
const TCP: Source = Source::part(Collector::Network, 2);
const ROUTE: Source = Source::part(Collector::Network, 3);

/// If Windows does not report changes, somebody has to look.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Network {
    adapters: Vec<Adapter>,
    /// `None`: nobody has asked for them yet, or Windows refused.
    reports: Option<[NetworkReports; 2]>,
}

/// A network adapter that is hardware.
#[derive(Clone, Copy, Debug)]
struct Adapter {
    id: NicId,
    index: u32,
    connected: bool,
}

impl Collect for Network {
    fn collect(&mut self, turn: &Turn<'_>) {
        if turn.due(Row::Push) {
            if self.reports.is_none() {
                // Before the first look, so that no change gets lost.
                let report = || turn.reporter(Change::Network);
                let adapters = NetworkReports::of_adapters(report());
                let routes = NetworkReports::of_routes(report());
                self.reports = adapters.ok().zip(routes.ok()).map(<[_; 2]>::from);
            }
            if self.reports.is_none() {
                turn.again(LOOK_AGAIN);
            }
            let nics = turn.run(ADAPTERS, || self.look(turn.shared()));
            turn.put(RawTick {
                nics,
                ..RawTick::default()
            });
            turn.put(RawTick {
                route: turn.run(ROUTE, || route(&self.adapters)),
                ..RawTick::default()
            });
        }
        if turn.due(Row::Net) {
            if !turn.due(Row::Push) {
                turn.put(RawTick {
                    nics: turn.run(ADAPTERS, || self.traffic(turn.shared())),
                    ..RawTick::default()
                });
            }
            turn.put(RawTick {
                tcp: turn.run(TCP, tcp),
                ..RawTick::default()
            });
        }
    }
}

impl Network {
    /// Finds out which adapters there are.
    fn look(&mut self, shared: &Shared) -> Result<Vec<RawNic>, Why> {
        let mut found = net::interfaces()?;
        found.retain(is_adapter);
        self.adapters = found.iter().map(Adapter::from).collect();
        // Without them, only the page of the adapter shows less.
        let addresses = net::addresses().unwrap_or_default();
        let info = |one: &Interface| {
            let more = addresses.iter().find(|more| more.luid == one.luid);
            NicInfo {
                id: NicId(one.luid),
                name: one.name.as_str().into(),
                description: one.description.as_str().into(),
                kind: kind(one.kind),
                addresses: more.map_or_else(Vec::new, |more| more.addresses.clone()),
                dns_suffix: more.and_then(|more| more.dns_suffix.as_deref().map(Arc::from)),
            }
        };
        shared.change_statics(|statics| statics.nics = found.iter().map(info).collect());
        Ok(found.iter().map(raw).collect())
    }

    fn traffic(&mut self, shared: &Shared) -> Result<Vec<RawNic>, Why> {
        let rows = self.adapters.iter();
        let rows: Result<Vec<_>, _> = rows.map(|one| net::interface(one.id.0)).collect();
        match rows {
            Ok(rows) if !rows.is_empty() => Ok(rows.iter().map(raw).collect()),
            // It is the first time, or one of them is gone.
            _ => self.look(shared),
        }
    }
}

impl From<&Interface> for Adapter {
    fn from(one: &Interface) -> Self {
        Self {
            id: NicId(one.luid),
            index: one.index,
            connected: one.connected,
        }
    }
}

/// Virtual ones are left out: with a VPN every byte would count twice.
fn is_adapter(one: &Interface) -> bool {
    one.hardware && !one.filter && kind(one.kind) != NicKind::Other
}

fn kind(number: u32) -> NicKind {
    match number {
        IF_TYPE_ETHERNET_CSMACD => NicKind::Ethernet,
        IF_TYPE_IEEE80211 => NicKind::WiFi,
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => NicKind::Mobile,
        _ => NicKind::Other,
    }
}

fn raw(one: &Interface) -> RawNic {
    let (rx, tx) = one.speed;
    // Without a connection, some drivers say 0 and others the highest number there is.
    let is_speed = |speed| speed > 0 && speed < u64::MAX;
    let link = (one.connected && is_speed(rx) && is_speed(tx)).then_some(LinkSpeed { rx, tx });
    RawNic {
        id: NicId(one.luid),
        rx: one.received,
        tx: one.sent,
        link: Sig::from_option(link, Why::NotSupported),
    }
}

fn tcp() -> Result<RawTcp, Why> {
    Ok(RawTcp {
        v4: net::tcp_segments(false)?,
        v6: net::tcp_segments(true)?,
    })
}

/// The adapter that leads to the internet.
fn route(adapters: &[Adapter]) -> Result<Option<NicId>, Why> {
    let Some(way) = net::way_out()? else {
        return Ok(None);
    };
    if let Some(direct) = adapters.iter().find(|one| one.index == way) {
        return Ok(Some(direct.id));
    }
    // Each of the next questions can fail, and then the others still can tell.
    let metrics: Vec<_> = net::addresses().unwrap_or_default();
    let metric = |luid| {
        let own = metrics.iter().find(|one| one.luid == luid);
        own.map_or(0, |one| one.metric)
    };
    let routes: Vec<_> = net::default_routes()
        .unwrap_or_default()
        .into_iter()
        .map(|(luid, far)| (NicId(luid), far.saturating_add(metric(luid))))
        .collect();
    let layers = net::layers().unwrap_or_default();
    below(way, &layers, &routes, adapters)
        .map(Some)
        .ok_or(Why::NotSupported)
}

/// The way leads into a VPN or a virtual switch. This finds the hardware that carries it.
fn below(
    way: u32,
    layers: &[(u32, u32)],
    routes: &[(NicId, u32)],
    adapters: &[Adapter],
) -> Option<NicId> {
    // What lies below the interface, layer by layer. The numbers can lead in a circle.
    let mut seen = vec![way];
    let mut next = 0;
    while let Some(higher) = seen.get(next).copied() {
        next = next.saturating_add(1);
        for (_, lower) in layers.iter().filter(|layer| layer.0 == higher) {
            if let Some(adapter) = adapters.iter().find(|one| one.index == *lower) {
                return Some(adapter.id);
            }
            if !seen.contains(lower) {
                seen.push(*lower);
            }
        }
    }
    // A VPN is not always above the hardware, but its own packets still need a way.
    let own = routes
        .iter()
        .filter(|(id, _)| adapters.iter().any(|one| one.id == *id));
    if let Some((id, _)) = own.min_by_key(|(_, far)| *far) {
        return Some(*id);
    }
    let mut connected = adapters.iter().filter(|one| one.connected);
    match (connected.next(), connected.next()) {
        (Some(only), None) => Some(only.id),
        _ => None,
    }
}

const ONLINE: Source = Source::part(Collector::Internet, 1);
const METERED: Source = Source::part(Collector::Internet, 2);

#[derive(Default)]
struct Internet {
    reports: Option<NetworkReports>,
}

impl Collect for Internet {
    fn collect(&mut self, turn: &Turn<'_>) {
        if self.reports.is_none() {
            let report = turn.reporter(Change::Internet);
            self.reports = NetworkReports::of_internet(report).ok();
        }
        if self.reports.is_none() {
            turn.again(LOOK_AGAIN);
        }
        turn.put(RawTick {
            online: turn.run(ONLINE, net::is_online),
            metered: turn.run(METERED, net::is_metered),
            ..RawTick::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, connected: bool) -> Adapter {
        Adapter {
            id: NicId(u64::from(index) * 100),
            index,
            connected,
        }
    }

    #[test]
    fn the_hardware_below_a_vpn_is_found() {
        let adapters = [adapter(5, true), adapter(6, true)];
        let find = |layers: &[(u32, u32)], routes: &[(NicId, u32)]| {
            below(9, layers, routes, &adapters).map(|id| id.0)
        };
        // Through two layers, and the circle does not matter.
        assert_eq!(find(&[(9, 8), (8, 9), (8, 6)], &[]), Some(600));
        // The VPN has no layer below it, but the packets to its server need a way.
        let routes = [(NicId(900), 0), (NicId(600), 50), (NicId(500), 20)];
        assert_eq!(find(&[(1, 5)], &routes), Some(500));
        // Nobody knows which of the two it is.
        assert_eq!(find(&[], &[]), None);
        let only = [adapter(5, true), adapter(6, false)];
        assert_eq!(below(9, &[], &[], &only), Some(NicId(500)));
    }

    #[test]
    fn a_speed_without_a_connection_is_missing() {
        let mut one = Interface {
            luid: 1,
            index: 1,
            kind: IF_TYPE_IEEE80211,
            name: String::new(),
            description: String::new(),
            hardware: true,
            filter: false,
            connected: true,
            received: 1,
            sent: 2,
            speed: (3, 4),
        };
        assert_eq!(raw(&one).link, Sig::Value(LinkSpeed { rx: 3, tx: 4 }));
        one.speed.1 = u64::MAX;
        assert_eq!(raw(&one).link, Sig::Unavailable(Why::NotSupported));
        assert!(is_adapter(&one));
        one.filter = true;
        assert!(!is_adapter(&one));
    }

    #[test]
    fn the_way_to_the_internet_is_one_of_the_adapters() {
        let mut adapters = net::interfaces().unwrap();
        adapters.retain(is_adapter);
        let adapters: Vec<_> = adapters.iter().map(Adapter::from).collect();
        if let Ok(Some(id)) = route(&adapters) {
            assert!(adapters.iter().any(|one| one.id == id));
        }
    }
}
