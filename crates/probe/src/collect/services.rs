//! Services, and the processes in which they run.

use super::{Collect, Entry};
use crate::{
    rounds::Turn,
    shared::{Change, Role},
    win::{self, ServiceReports},
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tasklumen_core::model::{
    Collector, Mono, Row, ServiceStart, Sig, SignalId, SignalSet, Why,
    raw::{RawService, RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Services,
    role: Role::Worker,
    rows: &[Row::Minute],
    signals: SignalSet::of(&[SignalId::SvcPids]),
    changes: &[Change::Services],
    early: false,
    on_bell: false,
    make: &|| Box::<Services>::default(),
};

/// Windows reports a service that is new or gone. The states are read again every minute, and every
/// two seconds while the page of the services is on the screen.
#[derive(Default)]
struct Services {
    reports: Option<ServiceReports>,
    configs: HashMap<String, Known>,
}

struct Known {
    start: Sig<ServiceStart>,
    host_group: Sig<Arc<str>>,
    description: Sig<Arc<str>>,
    at: Mono,
}

/// Hardly anybody changes how a service starts, and reading it costs a question for each of them.
const CONFIG_STAYS: Duration = Duration::from_secs(600);

impl Collect for Services {
    fn collect(&mut self, turn: &Turn<'_>) {
        if self.reports.is_none() {
            // Before the first look, so that no change gets lost.
            self.reports = win::services::Services::reports(turn.reporter(Change::Services)).ok();
        }
        let now = turn.shared().clock.now();
        turn.put(RawTick {
            services: turn.run(Collector::Services, || self.read(now)),
            ..RawTick::default()
        });
    }
}

impl Services {
    fn read(&mut self, now: Mono) -> Result<Vec<RawService>, Why> {
        let list = win::services::Services::open()?;
        let mut before = std::mem::take(&mut self.configs);
        let all = list.all()?.into_iter().map(|service| {
            let known = before
                .remove(&service.name)
                .filter(|known| now.since(known.at) < CONFIG_STAYS)
                .unwrap_or_else(|| Known::read(&list, &service.name, now));
            let row = RawService {
                name: service.name.as_str().into(),
                display_name: service.display_name.into(),
                state: service.state,
                pid: service.pid,
                shared: service.shared,
                per_user: service.per_user,
                start: known.start,
                host_group: known.host_group.clone(),
                description: known.description.clone(),
            };
            self.configs.insert(service.name, known);
            row
        });
        Ok(all.collect())
    }
}

impl Known {
    fn read(list: &win::services::Services, name: &str, at: Mono) -> Self {
        match list.config(name) {
            Ok(config) => Self {
                start: config.start.into(),
                host_group: Sig::from_option(
                    host_group(&config.command).map(Into::into),
                    Why::NotSupported,
                ),
                description: config
                    .description
                    .and_then(|text| match text.is_empty() {
                        true => Err(Why::NotSupported),
                        false => Ok(text.into()),
                    })
                    .into(),
                at,
            },
            Err(why) => Self {
                start: Sig::Unavailable(why),
                host_group: Sig::Unavailable(why),
                description: Sig::Unavailable(why),
                at,
            },
        }
    }
}

/// The group in `C:\Windows\system32\svchost.exe -k netsvcs -p`. Other programs can have an option
/// of the same name that means something else.
fn host_group(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    let program = words.next()?.trim_matches('"').to_lowercase();
    if !program.ends_with(r"\svchost.exe") {
        return None;
    }
    words.find(|word| word.eq_ignore_ascii_case("-k"))?;
    words.next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_core::model::ServiceState;

    #[test]
    fn the_services_of_this_pc_are_there() {
        let mut services = Services::default();
        let all = services.read(Mono(0)).unwrap();
        let rpc = all.iter().find(|one| &*one.name == "RpcSs").unwrap();
        assert_eq!(rpc.state, ServiceState::Running);
        assert!(rpc.pid != 0 && !rpc.display_name.is_empty());
        assert_eq!(rpc.start, Sig::Value(ServiceStart::Automatic));
        assert!(rpc.host_group.value().is_some());
        for one in &all {
            let runs = one.state != ServiceState::Stopped;
            assert!(runs || one.pid == 0, "{one:?}");
        }
        assert_eq!(
            services.read(Mono(1)).unwrap().len(),
            services.configs.len()
        );
    }

    #[test]
    fn only_the_host_of_windows_has_groups() {
        let group = |command| host_group(command);
        let host = r"C:\WINDOWS\System32\svchost.exe -k LocalServiceNetworkRestricted -p";
        assert_eq!(group(host), Some("LocalServiceNetworkRestricted"));
        assert_eq!(
            group(r#""C:\Windows\system32\SvcHost.exe" -K netsvcs"#),
            Some("netsvcs")
        );
        assert_eq!(group(r"C:\Windows\system32\svchost.exe"), None);
        assert_eq!(group(r"C:\Windows\system32\svchost.exe -k"), None);
        assert_eq!(group(r"C:\Tools\server.exe -k secret"), None);
        assert_eq!(group(""), None);
    }
}
