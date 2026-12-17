//! Who used the PC before the story: the apps, the services and the parts of Windows, each of them
//! as one, with the name and the key that the lists have for it.

use crate::{
    history::Resource,
    model::{AppKey, AppKind, raw::RawService, unix_seconds},
    sim::{
        catalog::{APPS, App, Home, ON_DEMAND, SYSTEM, SystemPart, TASKLUMEN},
        collect,
        noise::Noise,
        world::{Process, World},
    },
};
use std::{collections::BTreeMap, sync::Arc};

/// What somebody uses, in the units of [`Resource`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Use {
    pub(super) cpu: f64,
    pub(super) memory: f64,
    pub(super) io: f64,
    pub(super) gpu: f64,
    pub(super) net: f64,
}

impl Use {
    pub(super) fn get(&self, what: Resource) -> f64 {
        match what {
            Resource::Cpu => self.cpu,
            Resource::Memory => self.memory,
            Resource::Io => self.io,
            Resource::Gpu => self.gpu,
            Resource::Net => self.net,
        }
    }

    pub(super) fn add(&mut self, more: Self, part: f64) {
        self.cpu += more.cpu * part;
        self.memory += more.memory * part;
        self.io += more.io * part;
        self.gpu += more.gpu * part;
        self.net += more.net * part;
    }
}

#[derive(Clone, Debug)]
pub(super) struct Group {
    pub(super) key: AppKey,
    pub(super) name: Arc<str>,
    pub(super) kind: AppKind,
    pub(super) publisher: Option<Arc<str>>,
    /// On a usual day, on average over an hour in which the user is busy. Nothing for those that
    /// run only now and then.
    pub(super) usual: Use,
    /// The part of its work for the processor that gives way to everybody else.
    pub(super) low: f64,
    /// Since when its window has been open. The others are there all the time.
    pub(super) opened: Option<i64>,
    pub(super) noise: Noise,
}

impl Group {
    fn new(key: AppKey, name: &str, kind: AppKind, publisher: &str, noise: Noise) -> Self {
        Self {
            noise: noise.named(key.as_str()),
            key,
            name: name.into(),
            kind,
            publisher: (!publisher.is_empty()).then(|| publisher.into()),
            usual: Use::default(),
            low: 0.0,
            opened: None,
        }
    }

    fn of_app(app: &App, noise: Noise) -> Self {
        let (key, kind) = match app.home {
            Home::Package(family) => (AppKey::of_package(family), AppKind::Packaged),
            _ => {
                let file = app.parts[0].file;
                (AppKey::of_program(Some(app.publisher), file), AppKind::App)
            }
        };
        Self::new(key, app.name, kind, app.publisher, noise)
    }

    /// `services` are those that run in this process.
    fn of_process(
        process: &Process,
        services: &[&RawService],
        world: &World,
        noise: Noise,
    ) -> Self {
        let card = &process.card;
        let of_program = || AppKey::of_program(Some(&card.publisher), &card.file);
        let (key, name, kind) = match (services, &card.package) {
            ([service], _) => {
                let key = AppKey::of_service(&service.name, service.per_user);
                (key, &service.display_name, AppKind::Service)
            }
            ([first, ..], _) => {
                let group = first.host_group.value().unwrap_or(&first.name);
                (AppKey::of_host_group(group), group, AppKind::Service)
            }
            ([], package) => {
                if let Some(app) = world.units[process.unit].app {
                    return Self::of_app(app, noise);
                }
                match package {
                    Some((family, name)) => (AppKey::of_package(family), name, AppKind::Windows),
                    None if card.about.is_empty() => (of_program(), &card.file, AppKind::Windows),
                    None => (of_program(), &card.about, AppKind::Windows),
                }
            }
        };
        Self::new(key, name, kind, &card.publisher, noise)
    }

    pub(super) fn is_app(&self) -> bool {
        matches!(self.kind, AppKind::App | AppKind::Packaged)
    }
}

/// Everybody who runs when the story begins, and then those who run only now and then.
pub(super) fn groups(world: &World, noise: Noise) -> Vec<Group> {
    let services = collect::services(world);
    let processors = f64::from(world.pc.logical);
    let mut groups: BTreeMap<AppKey, Group> = BTreeMap::new();
    for (process, average) in world.processes.iter().zip(world.averages()) {
        let here = services
            .iter()
            .filter(|service| service.pid == process.id.pid);
        let new = Group::of_process(process, &here.collect::<Vec<_>>(), world, noise);
        let group = groups.entry(new.key.clone()).or_insert(new);
        let uses = Use {
            cpu: average.load / processors,
            memory: process.private as f64,
            io: average.disk,
            gpu: average.graphics,
            net: average.network,
        };
        group.usual.add(uses, 1.0);
        if process.priority() < 8 {
            group.low += uses.cpu;
        }
        let app = world.units[process.unit].app.filter(|_| group.is_app());
        if app.is_some_and(|app| !app.windows.is_empty() && app.name != TASKLUMEN) {
            let since = unix_seconds(process.id.start);
            group.opened = Some(group.opened.map_or(since, |first| first.min(since)));
        }
    }
    for group in groups.values_mut() {
        group.low /= group.usual.cpu.max(1e-9);
    }
    for app in APPS.iter().filter(|app| app.from_gib == ON_DEMAND) {
        let group = Group::of_app(app, noise);
        groups.entry(group.key.clone()).or_insert(group);
    }
    for part in SYSTEM.iter().filter(|part| !part.runs) {
        let group = of_part(part, noise);
        groups.entry(group.key.clone()).or_insert(group);
    }
    groups.into_values().collect()
}

fn of_part(part: &SystemPart, noise: Noise) -> Group {
    let company = "Microsoft Corporation";
    let key = AppKey::of_program(Some(company), part.file);
    Group::new(key, part.about, AppKind::Windows, company, noise)
}
