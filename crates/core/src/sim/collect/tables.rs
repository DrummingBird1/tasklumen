//! Windows on the screen, services and sessions.

use super::Moment;
use crate::{
    model::{
        ProcId, SecurityList, ServiceRow, ServiceState, SessionRow, SessionState, Sig, SignalId,
        Why, WindowFlags,
        raw::{RawHungWindow, RawService, RawTopWindow, RawWindows},
    },
    sim::{
        catalog::{Host, SERVICES},
        world::{OTHER_SESSION, Process, SESSION, World},
    },
};
use std::{sync::Arc, time::Duration};

/// Windows gives every service of a person a name that ends with the number of the sign-in.
fn personal(name: &str, session: u32) -> Arc<str> {
    let sign_in = if session == OTHER_SESSION {
        "9b03e"
    } else {
        "4c1f2"
    };
    format!("{name}_{sign_in}").into()
}

fn hwnd(process: &Process, place: usize) -> isize {
    (process.id.pid as isize) * 64 + place as isize * 2
}

pub(super) fn windows(world: &World) -> RawWindows {
    let mut windows = RawWindows::default();
    // The window in front comes first, as Windows tells them.
    let mut units: Vec<usize> = (0..world.units.len()).collect();
    units.sort_by_key(|unit| world.now.front != Some(*unit));
    for place in units {
        let unit = &world.units[place];
        let mut of_unit = world
            .processes
            .iter()
            .filter(|process| process.unit == place);
        let Some(owner) = of_unit.find(|process| process.session == SESSION) else {
            continue;
        };
        let hangs = world.now.hung.contains(&place);
        let titles = unit.app.map_or(&[][..], |app| app.windows);
        // Programs built on a browser tell Windows how to group their windows.
        let parts = unit.app.map_or(&[][..], |app| app.parts);
        let grouped = parts.iter().any(|part| part.args.contains("--type="));
        let app_id = owner.card.app_id.clone();
        let app_id = app_id.or_else(|| grouped.then(|| unit.name.replace(' ', "").into()));
        let mut add = |title: &str, flags: WindowFlags| {
            windows.tops.push(RawTopWindow {
                hwnd: hwnd(owner, windows.tops.len()),
                pid: owner.id.pid,
                title: title.into(),
                flags,
                app_id: app_id.clone(),
            });
        };
        let front = world.now.front == Some(place);
        for (place, title) in titles.iter().enumerate() {
            let minimized = !front && world.noise().named(title).at(0) < 0.4;
            add(
                title,
                WindowFlags {
                    minimized,
                    ..WindowFlags::default()
                },
            );
            if place == 0 && *unit.name == *"Marrowstone Paint" {
                add(
                    "Layers",
                    WindowFlags {
                        tool: true,
                        ..WindowFlags::default()
                    },
                );
            }
            if place == 0 && *unit.name == *"Quillbrook Writer" {
                add(
                    "Find and replace",
                    WindowFlags {
                        owned: true,
                        ..WindowFlags::default()
                    },
                );
            }
        }
        if *unit.name == *"explorer.exe" {
            add(
                "Documents",
                WindowFlags {
                    minimized: true,
                    ..WindowFlags::default()
                },
            );
        } else if titles.is_empty() && hangs {
            add(&unit.name, WindowFlags::default());
        }
        if hangs {
            let own = windows.tops.iter().find(|top| top.pid == owner.id.pid);
            windows.hung.push(RawHungWindow {
                hwnd: own.map_or(0, |top| top.hwnd),
                pid: owner.id.pid,
                debugged: Sig::Value(world.now.debugged.contains(&place)),
                minimized: false,
            });
        }
    }
    windows
}

pub(super) fn sessions(world: &World, at: Moment) -> Vec<SessionRow> {
    let nobody = Sig::Unavailable(Why::NotSupported);
    let mut sessions = vec![SessionRow {
        id: SESSION,
        state: SessionState::Active,
        own: true,
        user: Sig::Value("robin".into()),
        signin: Sig::Value(world.signed_in),
        idle: Sig::Value(Duration::from_millis(at.story_ms % 9_000)),
        client: nobody.clone(),
    }];
    let other = world
        .processes
        .iter()
        .find(|process| process.session == OTHER_SESSION);
    if let Some(first) = other {
        let since = world.filetime(at.story_ms).saturating_sub(first.id.start);
        sessions.push(SessionRow {
            id: OTHER_SESSION,
            state: SessionState::Disconnected,
            own: false,
            user: Sig::Value("sam".into()),
            signin: Sig::Value(first.id.start),
            idle: Sig::Value(Duration::from_micros(since / 10)),
            client: nobody,
        });
    }
    sessions
}

pub(in crate::sim) fn services(world: &World) -> Vec<RawService> {
    let hosts = |name: &str| -> Vec<&Process> {
        let hosts = world.processes.iter();
        hosts
            .filter(|process| process.card.services.contains(&name))
            .collect()
    };
    let mut rows = Vec::new();
    for service in SERVICES {
        let hosts = hosts(service.name);
        let (group, shared) = match service.host {
            Host::Program(_) => (Sig::Unavailable(Why::NotSupported), false),
            Host::Alone(group) | Host::Together(group) | Host::Person(group) => {
                let name = group.split(' ').next().unwrap_or(group);
                (Sig::Value(name.into()), true)
            }
        };
        let per_user = matches!(service.host, Host::Person(_));
        let row = |pid: u32, name: Arc<str>, display_name: Arc<str>| RawService {
            name,
            display_name,
            state: if pid == 0 {
                ServiceState::Stopped
            } else {
                ServiceState::Running
            },
            pid,
            shared,
            per_user,
            start: Sig::Value(service.start),
            host_group: group.clone(),
            description: Sig::Value(service.about.into()),
        };
        if per_user {
            rows.extend(hosts.iter().map(|host| {
                row(
                    host.id.pid,
                    personal(service.name, host.session),
                    personal(service.display_name, host.session),
                )
            }));
        } else {
            let pid = hosts.first().map_or(0, |host| host.id.pid);
            rows.push(row(pid, service.name.into(), service.display_name.into()));
        }
    }
    let parts = world
        .units
        .iter()
        .filter_map(|unit| unit.app)
        .flat_map(|app| app.parts);
    for service in parts.filter_map(|part| part.service) {
        rows.push(RawService {
            name: service.name.into(),
            display_name: service.display_name.into(),
            state: if hosts(service.name).is_empty() {
                ServiceState::Stopped
            } else {
                ServiceState::Running
            },
            pid: hosts(service.name).first().map_or(0, |host| host.id.pid),
            shared: false,
            per_user: false,
            start: Sig::Value(crate::model::ServiceStart::Automatic),
            host_group: Sig::Unavailable(Why::NotSupported),
            description: Sig::Value(service.about.into()),
        });
    }
    rows
}

/// The same with the start time of each process, as the questions need them.
pub(in crate::sim) fn service_rows(world: &World) -> Vec<ServiceRow> {
    let proc = |pid: u32| -> Option<ProcId> {
        let mut ids = world.processes.iter().map(|process| process.id);
        ids.find(|id| id.pid == pid)
    };
    services(world)
        .into_iter()
        .map(|service| ServiceRow {
            proc: proc(service.pid),
            name: service.name,
            display_name: service.display_name,
            state: service.state,
            shared: service.shared,
            per_user: service.per_user,
            start: service.start,
            host_group: service.host_group,
            description: service.description,
        })
        .collect()
}

pub(super) fn security() -> SecurityList {
    let services = [
        "WinDefend",
        "WdNisSvc",
        "MDCoreSvc",
        "SecurityHealthService",
        "wscsvc",
    ];
    SecurityList {
        services: services.map(Into::into).into(),
        folders: vec![r"C:\ProgramData\Microsoft\Windows Defender\Platform".into()],
    }
}

pub(super) fn event_sources() -> Vec<(SignalId, Sig<()>)> {
    SignalId::EVENTS
        .iter()
        .map(|signal| (*signal, Sig::Value(())))
        .collect()
}
