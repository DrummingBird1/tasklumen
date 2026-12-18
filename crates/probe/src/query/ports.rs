//! Which process uses which port.

use super::failed;
use crate::{
    collect::{Collect, Entry, proc::running},
    rounds::Turn,
    shared::Role,
    win::{ports::ports, services::Services},
};
use tasklumen_core::{
    derive::port_rows,
    model::{Collector, Found, Proto, Refused, Row, ServiceRow, Sig, SignalSet, Why, raw::RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Ports,
    role: Role::Worker,
    rows: &[Row::Ports],
    signals: SignalSet::EMPTY,
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::new(Ports),
};

struct Ports;

impl Collect for Ports {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            ports: turn.run(Collector::Ports, ports),
            ..RawTick::default()
        });
    }
}

/// [`Found::Ports`], with the owners that `tasklumen_core::derive::port_rows` finds.
pub(super) fn owners(port: Option<u16>, proto: Option<Proto>) -> Result<Found, Refused> {
    let mut all = ports().map_err(failed)?;
    all.retain(|one| {
        port.is_none_or(|port| one.local.port() == port)
            && proto.is_none_or(|proto| one.proto == proto)
    });
    // In this order: whoever ended before the list cannot have got the number of an owner.
    let running = running().map_err(failed)?;
    let services = Services::open().and_then(|services| services.all());
    let services: Vec<_> = services
        .unwrap_or_default()
        .into_iter()
        .map(|service| ServiceRow {
            proc: running.iter().copied().find(|id| id.pid == service.pid),
            name: service.name.into(),
            display_name: service.display_name.into(),
            state: service.state,
            shared: service.shared,
            per_user: service.per_user,
            start: Sig::Unavailable(Why::NotSampledYet),
            host_group: Sig::Unavailable(Why::NotSampledYet),
            description: Sig::Unavailable(Why::NotSampledYet),
        })
        .collect();
    Ok(Found::Ports(port_rows(&all, running, &services)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::own_process;
    use std::net::TcpListener;
    use tasklumen_core::model::PortRow;

    #[test]
    fn the_owner_of_a_port_is_found() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let Ok(Found::Ports(found)) = owners(Some(port), Some(Proto::Tcp)) else {
            panic!("no ports");
        };
        let own = Some(own_process().unwrap());
        assert!(found.iter().any(|row| row.owner == own), "{found:?}");
        assert!(found.iter().all(|row| row.local.port() == port));
    }

    /// Windows itself listens there on every PC.
    #[test]
    fn a_port_of_windows_has_its_service() {
        let Ok(Found::Ports(found)) = owners(Some(135), Some(Proto::Tcp)) else {
            panic!("no ports");
        };
        let is_it = |row: &&PortRow| row.services.iter().any(|name| name.starts_with("Rpc"));
        assert!(found.iter().any(|row| is_it(&row)), "{found:?}");
    }
}
