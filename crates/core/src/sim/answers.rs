//! Answers the questions of the screen about the simulated PC.

use super::{
    catalog::{Home, Host, SERVICES, TASKLUMEN},
    collect::{columns, ports, service_rows},
    icon::icon,
    noise::hash,
    scenario::Actor,
    world::{Account, Process, World},
};
use crate::{
    derive::port_rows,
    model::{
        Answer, Found, IconOf, Impact, Locker, Lockers, Mono, NicId, ProcDetails, Proto, Query,
        Ratio, Refused, ServiceDetails, Sig, StartupItem, StartupSource, Why, WiFi,
    },
};
use std::sync::Arc;

pub(super) fn answer(query: &Query, world: &World, now: Mono) -> Answer {
    let result = match query {
        Query::FileLockers {
            path,
            network_ok,
            below,
        } => lockers(world, path, *network_ok, *below).map(Found::Lockers),
        Query::PortOwners { port, proto } => Ok(owners(world, *port, *proto)),
        Query::ProcDetails(id) => {
            let process = world.processes.iter().find(|process| process.id == *id);
            process
                .map(|process| Found::Process(Box::new(details(world, process, now))))
                .ok_or(Refused::Ended)
        }
        Query::ServiceConfig(name) => service(world, name)
            .map(|details| Found::Service(Box::new(details)))
            .ok_or(Refused::NotFound),
        Query::StartupItems => Ok(Found::Startup(startup(world))),
        Query::Icon { of, size } => Ok(Found::Icon(icon_of(world, of, *size))),
        Query::WiFi(nic) => wifi(world, *nic).map(Found::WiFi),
    };
    Answer { done: true, result }
}

/// Which app works with files of this kind.
const FILES: &[(&str, &str)] = &[
    (".pdf", "Foldaway PDF"),
    (".qbw", "Quillbrook Writer"),
    (".qbs", "Brightacre Sheets"),
    (".lfv", "Lanternfish Video"),
    (".mp4", "Lanternfish Video"),
    (".png", "Marrowstone Paint"),
    (".jpg", "Orchardline Photos"),
    (".rs", "Mossgate Code"),
    (".db", "Bluethistle Database"),
];

fn lockers(world: &World, path: &str, network_ok: bool, below: bool) -> Result<Lockers, Refused> {
    if let Some(rest) = path.strip_prefix(r"\\") {
        let server = rest.split('\\').next().unwrap_or_default();
        // Names such as \\.\ and \\?\ lead past the checks of Windows.
        return Err(if matches!(server, "" | "." | "?") {
            Refused::NotAPath
        } else if network_ok {
            Refused::NotFound
        } else {
            Refused::LeavesThisPc {
                server: server.to_owned(),
            }
        });
    }
    let letters = path.as_bytes();
    let is_path = letters.len() >= 3
        && letters[0].is_ascii_alphabetic()
        && letters[1] == b':'
        && letters[2] == b'\\'
        && !path[3..].contains(['<', '>', '"', '|', '?', '*', ':', '\0']);
    if !is_path {
        return Err(Refused::NotAPath);
    }
    if world
        .pc
        .disk_of(letters[0].to_ascii_uppercase().into())
        .is_none()
    {
        return Err(Refused::NotFound);
    }
    let lower = path.to_lowercase();
    let mut found = Vec::new();
    let mut holds = |who: &'static str, file: &str, likely: bool| {
        let unit = world.unit_of(Actor(who));
        let process = world
            .processes
            .iter()
            .find(|process| Some(process.unit) == unit);
        if let Some(process) = process {
            found.push(Locker {
                proc: process.id,
                file: file.into(),
                service: for_people(world, process).into_iter().next(),
                likely,
            });
        }
    };
    for (ending, who) in FILES {
        if lower.ends_with(ending) {
            holds(who, path, true);
        } else if below && hash(&format!("{lower}{ending}")).is_multiple_of(4) {
            let name = path.trim_end_matches('\\');
            holds(who, &format!(r"{name}\draft{ending}"), true);
        }
    }
    if below {
        // It watches whole folders.
        holds("Harbor Sync", path, false);
    }
    Ok(Lockers {
        found,
        complete: true,
    })
}

fn owners(world: &World, port: Option<u16>, proto: Option<Proto>) -> Found {
    let running = world.processes.iter().map(|process| process.id);
    let mut rows = port_rows(&ports(world), running, &service_rows(world));
    rows.retain(|row| {
        port.is_none_or(|port| row.local.port() == port)
            && proto.is_none_or(|proto| row.proto == proto)
    });
    Found::Ports(rows)
}

fn details(world: &World, process: &Process, now: Mono) -> ProcDetails {
    let app = world.units[process.unit].app;
    let version = match app {
        Some(app) => {
            let number = hash(app.name);
            format!(
                "{}.{}.{}",
                1 + number % 9,
                number / 9 % 20,
                number / 180 % 4000
            )
        }
        None => format!("10.0.{}.1", world.pc.build),
    };
    let product = app.map_or("Microsoft Windows Operating System", |app| app.name);
    let program = process.card.path.is_some();
    let told = |text: &str| {
        if program {
            Sig::Value(text.into())
        } else {
            Sig::Unavailable(Why::NotSupported)
        }
    };
    ProcDetails {
        id: process.id,
        slow: columns(world, process, now),
        services: for_people(world, process),
        version: told(&version),
        product: told(product),
    }
}

/// What people call the services in this process.
fn for_people(world: &World, process: &Process) -> Vec<Arc<str>> {
    let mut names: Vec<Arc<str>> = service_rows(world)
        .into_iter()
        .filter(|row| row.proc == Some(process.id))
        .map(|row| row.display_name)
        .collect();
    names.sort_unstable();
    names
}

fn service(world: &World, name: &str) -> Option<ServiceDetails> {
    let row = service_rows(world)
        .into_iter()
        .find(|row| *row.name == *name)?;
    let host = row
        .proc
        .and_then(|id| world.processes.iter().find(|process| process.id == id));
    let known = SERVICES
        .iter()
        .find(|service| name == service.name || name.starts_with(service.name) && row.per_user);
    let command_line = host.map(|host| host.card.command_line.clone()).or_else(|| {
        known.map(|service| match service.host {
            Host::Program(file) => format!(r"C:\Windows\System32\{file}").into(),
            Host::Alone(group) | Host::Together(group) | Host::Person(group) => {
                format!(r"C:\Windows\System32\svchost.exe -k {group}").into()
            }
        })
    });
    let account = match host.map(|host| host.card.account) {
        Some(Account::LocalService) => r"NT AUTHORITY\LocalService",
        Some(Account::NetworkService) => r"NT AUTHORITY\NetworkService",
        _ => "LocalSystem",
    };
    // Nearly everything needs to call other programs.
    let basis = "RpcSs";
    let needs = match name {
        "RpcSs" => vec!["RpcEptMapper", "DcomLaunch"],
        "RpcEptMapper" | "DcomLaunch" => Vec::new(),
        "AudioSrv" => vec!["AudioEndpointBuilder", basis],
        "mpssvc" => vec!["BFE"],
        _ => vec![basis],
    };
    let needed_by = match name {
        "RpcSs" => vec!["Schedule", "Winmgmt", "AudioSrv", "wuauserv", "Spooler"],
        "AudioEndpointBuilder" => vec!["AudioSrv"],
        "BFE" => vec!["mpssvc"],
        _ => Vec::new(),
    };
    let names =
        |names: Vec<&'static str>| -> Vec<Arc<str>> { names.into_iter().map(Into::into).collect() };
    Some(ServiceDetails {
        name: row.name,
        display_name: row.display_name,
        description: row.description,
        start: row.start,
        command_line: Sig::from_option(command_line, Why::SourceFailed),
        account: Sig::Value(account.into()),
        needs: Sig::Value(names(needs)),
        needed_by: Sig::Value(names(needed_by)),
    })
}

/// The apps that start by themselves, and one that the user has switched off.
fn startup(world: &World) -> Vec<StartupItem> {
    let mut items = Vec::new();
    for (place, unit) in world
        .units
        .iter()
        .enumerate()
        .filter(|(_, unit)| !unit.gone)
    {
        let Some(app) = unit
            .app
            .filter(|app| app.windows.is_empty() || app.habit.net > 8)
        else {
            continue;
        };
        let mut of_unit = world
            .processes
            .iter()
            .filter(|process| process.unit == place);
        let Some(first) = of_unit.find(|process| process.card.account == Account::Person) else {
            continue;
        };
        let number = hash(app.name);
        let off = number.is_multiple_of(5);
        let source = match app.home {
            Home::Package(_) => StartupSource::Package,
            Home::User(_) if number.is_multiple_of(3) => StartupSource::UserFolder,
            Home::User(_) => StartupSource::UserRun,
            Home::Programs(_) if number.is_multiple_of(4) => StartupSource::ScheduledTask,
            Home::Programs(_) => StartupSource::MachineRun,
        };
        items.push(StartupItem {
            name: app.name.into(),
            publisher: Sig::Value(app.publisher.into()),
            command: first.card.command_line.clone(),
            source,
            enabled: Sig::Value(!off),
            disabled_at: off.then(|| world.signed_in.saturating_sub(9 * 86_400 * 10_000_000)),
            running: Some(first.id),
            needs_admin: source == StartupSource::MachineRun,
            impact: Sig::Value(Impact::of(
                (f64::from(app.habit.burst) * 1.8) as u64,
                u64::from(app.habit.disk) * 30_000,
            )),
        });
    }
    items.retain(|item| *item.name != *TASKLUMEN);
    items
}

fn icon_of(world: &World, of: &IconOf, size: u16) -> crate::model::Icon {
    let process = match of {
        IconOf::Process(id) => world.processes.iter().find(|process| process.id == *id),
        IconOf::Program(path) => world.processes.iter().find(|process| {
            let own = process.card.path.as_deref();
            own.is_some_and(|own| own.eq_ignore_ascii_case(path))
        }),
    };
    match (process.map(|process| &world.units[process.unit]), of) {
        (Some(unit), _) => icon(&unit.name, unit.app.is_none(), size),
        (None, IconOf::Program(path)) => icon(path, false, size),
        (None, IconOf::Process(_)) => icon("", true, size),
    }
}

fn wifi(world: &World, nic: NicId) -> Result<WiFi, Refused> {
    if nic != super::pc::NIC || !world.pc.wireless || world.now.offline {
        return Err(Refused::NotFound);
    }
    let strength = 0.62 + 0.3 * world.noise().named("wifi").drift(world.second(), 30);
    let signal = Ratio::of(strength, 1.0)
        .into_result()
        .map_err(|_| Refused::NotFound)?;
    Ok(WiFi {
        name: "Lantern".into(),
        signal,
    })
}
