//! What a group is called, and by what the history recognises it.

use super::rules::Bond;
use crate::model::{
    AppKey, AppKind, Identity, Package, ProcClass, ProcRow, ServiceRow, Sig, Title,
};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(super) struct Face {
    pub(super) key: AppKey,
    pub(super) kind: AppKind,
    pub(super) title: Title,
    pub(super) publisher: Option<Arc<str>>,
}

/// The process that gives its group the name, with what is known about it.
#[derive(Clone, Copy)]
pub(super) struct Lead<'a> {
    pub(super) row: &'a ProcRow,
    /// `None` as long as the group is only a guess from names.
    pub(super) identity: Option<&'a Identity>,
    /// The services that run in it.
    pub(super) services: &'a [&'a ServiceRow],
    pub(super) bond: Option<&'a Bond>,
}

impl Face {
    pub(super) fn of(lead: Lead<'_>) -> Self {
        let row = lead.row;
        let by_name = Self {
            key: AppKey::of_program(None, &row.name),
            kind: match row.class {
                ProcClass::Program => AppKind::App,
                _ => AppKind::Windows,
            },
            title: Title::Name(row.name.clone()),
            publisher: None,
        };
        let Some(identity) = lead.identity.filter(|_| row.class == ProcClass::Program) else {
            return by_name;
        };
        let publisher = identity.company.clone();
        if lead.bond == Some(&Bond::Machines) {
            return Self {
                // The name differs from machine to machine, and the group is for all of them.
                key: AppKey::of_program(None, "vmmem"),
                kind: AppKind::Windows,
                title: Title::VirtualMachines,
                publisher,
            };
        }
        if !lead.services.is_empty() {
            return Self {
                key: key_of_host(row, identity, lead.services),
                kind: AppKind::Service,
                title: title_of_host(lead.services),
                publisher,
            };
        }
        let package = identity.package.value().and_then(Option::as_ref);
        let name = package
            .and_then(|package| package.display_name.as_ref())
            .and_then(text)
            .or_else(|| identity.description.as_ref().and_then(text))
            .unwrap_or_else(|| row.name.clone());
        let (key, kind) = match package {
            Some(Package { family, .. }) => (AppKey::of_package(family), AppKind::Packaged),
            None => {
                let is_windows = identity.core || identity.critical == Sig::Value(true);
                let kind = if is_windows {
                    AppKind::Windows
                } else {
                    AppKind::App
                };
                (AppKey::of_program(publisher.as_deref(), &row.name), kind)
            }
        };
        Self {
            key,
            kind,
            title: Title::Name(name),
            publisher,
        }
    }
}

/// Some programs fill the fields of their file with spaces.
fn text(text: &Arc<str>) -> Option<Arc<str>> {
    let trimmed = text.trim();
    if trimmed.len() == text.len() {
        return (!text.is_empty()).then(|| text.clone());
    }
    (!trimmed.is_empty()).then(|| trimmed.into())
}

fn key_of_host(row: &ProcRow, identity: &Identity, services: &[&ServiceRow]) -> AppKey {
    if let [service] = services {
        return AppKey::of_service(&service.name, service.per_user);
    }
    let mut groups = services
        .iter()
        .filter_map(|service| service.host_group.value());
    match groups.next() {
        Some(group) if groups.all(|other| other == group) => AppKey::of_host_group(group),
        _ => AppKey::of_program(identity.company.as_deref(), &row.name),
    }
}

fn title_of_host(services: &[&ServiceRow]) -> Title {
    let [service] = services else {
        return Title::SharedHost(services.len().try_into().unwrap_or(u32::MAX));
    };
    let name = text(&service.display_name).unwrap_or_else(|| service.name.clone());
    // Windows adds the number of the sign-in to a service of the type "per user".
    match name.rsplit_once('_') {
        Some((stem, _)) if service.per_user && !stem.is_empty() => Title::ServiceHost(stem.into()),
        _ => Title::ServiceHost(name),
    }
}
