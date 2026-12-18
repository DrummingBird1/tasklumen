//! Services, ports and sessions.
//!
//! Windows names a process by its bare number there. The number is looked up in a list of processes
//! that was read later: then a process that has it now and is older than the entry is the right one.

use super::{
    held::{Held, Moment, Waiting},
    processes::Running,
};
use crate::model::{
    Mono, Pace, PortRow, ProcId, Proto, Row, Sec, SecurityList, ServiceRow, SessionRow, Sig,
    raw::{RawPort, RawService, RawTick},
};
use std::{collections::HashMap, sync::Arc};

#[derive(Debug)]
pub(super) struct Tables {
    new_services: Waiting<Vec<RawService>>,
    services: Held<Arc<Vec<ServiceRow>>>,
    new_ports: Waiting<Vec<RawPort>>,
    ports: Held<Arc<Vec<PortRow>>>,
    sessions: Held<Arc<Vec<SessionRow>>>,
    signin: Held<u64>,
    restart_pending: Held<bool>,
    security: Held<SecurityList>,
}

impl Tables {
    pub(super) fn new() -> Self {
        Self {
            new_services: Waiting::default(),
            services: Held::new(Row::Minute),
            new_ports: Waiting::default(),
            ports: Held::new(Row::Ports),
            sessions: Held::new(Row::Sessions),
            signin: Held::new(Row::Once),
            restart_pending: Held::new(Row::RestartPending),
            security: Held::new(Row::Once),
        }
    }

    pub(super) fn take(&mut self, raw: &RawTick, running: &Running, moment: Moment<'_>) {
        self.signin.keep_new(&raw.signin);
        self.restart_pending.keep_new(&raw.restart_pending);
        self.security.keep_new(&raw.security);
        if let Some(sessions) = &raw.sessions {
            let rows = sessions.data.clone().map(|mut rows| {
                rows.sort_by_key(|session| session.id);
                rows
            });
            self.sessions.share(sessions.at, rows);
        }
        if let Some(services) = self.new_services.next(&raw.services, running.read()) {
            let owner = |pid| running.owner(pid, services.at, moment);
            let rows = services.data.map(|services| {
                let mut rows: Vec<_> = services
                    .into_iter()
                    .map(|it| service_row(it, owner))
                    .collect();
                rows.sort_by(|one, other| one.name.cmp(&other.name));
                rows
            });
            self.services.share(services.at, rows);
        }
        if let Some(ports) = self.new_ports.next(&raw.ports, running.read()) {
            let rows = ports.data.map(|rows| {
                let services = match self.services.last() {
                    Some(Ok(services)) => &services[..],
                    _ => &[],
                };
                let mut rows = port_rows(&rows, running.at(ports.at, moment), services);
                rows.sort_by_key(|row| (row.proto == Proto::Udp, row.local, row.remote, row.pid));
                rows
            });
            self.ports.share(ports.at, rows);
        }
    }

    /// The services with the time at which they were read.
    pub(super) fn services(&self, moment: Moment<'_>) -> Sig<(Mono, &[ServiceRow])> {
        let read = self.services.at().unwrap_or(moment.now);
        self.services
            .current(moment)
            .map(|services| (read, &services[..]))
    }

    pub(super) fn security(&self) -> Option<&SecurityList> {
        self.security.last()?.ok()
    }

    pub(super) fn services_section(&self, moment: Moment<'_>) -> Sec<Vec<ServiceRow>> {
        self.services.section(moment)
    }

    /// `None` while nobody looks at the ports. After that the last ones stay for a moment, so that
    /// whoever comes back does not find an empty page.
    pub(super) fn ports_section(&self, moment: Moment<'_>) -> Option<Sec<Vec<PortRow>>> {
        let is_read = matches!(moment.table.pace(Row::Ports), Pace::Every(_));
        let ports = self.ports.section(moment);
        (is_read || ports.data.value().is_some()).then_some(ports)
    }

    pub(super) fn sessions_section(&self, moment: Moment<'_>) -> Sec<Vec<SessionRow>> {
        self.sessions.section(moment)
    }

    pub(super) fn signin(&self, moment: Moment<'_>) -> Sig<u64> {
        self.signin.current(moment).map(|signin| *signin)
    }

    pub(super) fn restart_pending(&self, moment: Moment<'_>) -> Sig<bool> {
        self.restart_pending
            .current(moment)
            .map(|is_pending| *is_pending)
    }
}

fn service_row(service: RawService, owner: impl Fn(u32) -> Option<ProcId>) -> ServiceRow {
    ServiceRow {
        proc: (service.pid != 0).then(|| owner(service.pid)).flatten(),
        name: service.name,
        display_name: service.display_name,
        state: service.state,
        shared: service.shared,
        per_user: service.per_user,
        start: service.start,
        host_group: service.host_group,
        description: service.description,
    }
}

/// The services, sorted by the process in which they run.
pub(crate) struct Hosts<'a>(Vec<(ProcId, &'a ServiceRow)>);

impl<'a> Hosts<'a> {
    pub(crate) fn of(services: &'a [ServiceRow]) -> Self {
        let mut hosts: Vec<_> = services
            .iter()
            .filter_map(|service| Some((service.proc?, service)))
            .collect();
        hosts.sort_by_key(|(id, _)| *id);
        Self(hosts)
    }

    /// The services in one process.
    pub(crate) fn services(&self, id: ProcId) -> impl ExactSizeIterator<Item = &'a ServiceRow> {
        let first = self.0.partition_point(|(host, _)| *host < id);
        let rest = &self.0[first..];
        let count = rest.partition_point(|(host, _)| *host == id);
        rest[..count].iter().map(|(_, service)| *service)
    }
}

/// Finds the owner of each port. The page for ports and the question "who uses this port" share it.
///
/// `running` are all processes, read after the ports.
pub fn port_rows(
    ports: &[RawPort],
    running: impl IntoIterator<Item = ProcId>,
    services: &[ServiceRow],
) -> Vec<PortRow> {
    let running: HashMap<u32, ProcId> = running.into_iter().map(|id| (id.pid, id)).collect();
    let hosts = Hosts::of(services);
    let row = |port: &RawPort| {
        // Windows gives a connection without an owner to number 0.
        let owner = running.get(&port.pid).filter(|id| id.pid != 0);
        let owner = owner.filter(|id| port.opened.is_none_or(|opened| id.start <= opened));
        PortRow {
            proto: port.proto,
            local: port.local,
            remote: port.remote,
            state: port.state,
            pid: port.pid,
            owner: owner.copied(),
            services: owner.map_or(Vec::new(), |owner| services_behind(port, *owner, &hosts)),
        }
    };
    ports.iter().map(row).collect()
}

/// The service that uses a port, or all that it can be.
fn services_behind(port: &RawPort, owner: ProcId, hosts: &Hosts<'_>) -> Vec<Arc<str>> {
    let services = hosts.services(owner);
    // Windows keeps the name to itself for its own services, unless an administrator asks.
    match port.service.as_ref().filter(|service| !service.is_empty()) {
        Some(service) if services.len() != 1 => vec![service.clone()],
        _ => services.map(|service| service.name.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ServiceState, Why};

    fn service(name: &str, proc: Option<ProcId>) -> ServiceRow {
        let missing = Why::NotSupported;
        ServiceRow {
            name: name.into(),
            display_name: name.into(),
            state: ServiceState::Running,
            proc,
            shared: true,
            per_user: false,
            start: Sig::Unavailable(missing),
            host_group: Sig::Unavailable(missing),
            description: Sig::Unavailable(missing),
        }
    }

    fn port(pid: u32, opened: Option<u64>, service: Option<&str>) -> RawPort {
        RawPort {
            proto: Proto::Tcp,
            local: ([127, 0, 0, 1], 80).into(),
            remote: None,
            state: None,
            pid,
            opened,
            service: service.map(Into::into),
        }
    }

    const fn id(pid: u32, start: u64) -> ProcId {
        ProcId { pid, start }
    }

    #[test]
    fn a_port_belongs_only_to_a_process_that_was_there_when_it_was_opened() {
        let running = [id(0, 0), id(4, 0), id(8, 500)];
        let owner = |pid, opened| port_rows(&[port(pid, opened, None)], running, &[])[0].owner;
        assert_eq!(owner(8, Some(500)), Some(id(8, 500)));
        assert_eq!(owner(8, Some(499)), None);
        assert_eq!(owner(8, None), Some(id(8, 500)));
        assert_eq!(owner(4, Some(1)), Some(id(4, 0)));
        // The end of a connection that nobody owns any more, and a process that has ended.
        assert_eq!(owner(0, Some(1)), None);
        assert_eq!(owner(12, Some(1)), None);
    }

    #[test]
    fn of_several_services_the_one_that_windows_names_counts() {
        let running = [id(8, 0), id(12, 0), id(16, 0)];
        let services = [
            service("Dnscache", Some(id(12, 0))),
            service("Spooler", Some(id(8, 0))),
            service("Dhcp", Some(id(12, 0))),
            service("Old", Some(id(16, 7))),
            service("Stopped", None),
        ];
        let names = |pid, named| {
            let rows = port_rows(&[port(pid, None, named)], running, &services);
            rows[0].services.join(" ")
        };
        assert_eq!(names(8, None), "Spooler");
        assert_eq!(names(12, Some("Dhcp")), "Dhcp");
        assert_eq!(names(12, None), "Dnscache Dhcp");
        assert_eq!(names(12, Some("")), "Dnscache Dhcp");
        assert_eq!(names(16, None), "");
    }
}
