//! The groups as a snapshot holds them: their sums, their section, and whether an app may be
//! closed.

use super::{
    Group, Grouper, Known,
    faces::{Face, Lead},
    paths::{is_inside, same_name},
};
use crate::{
    derive::{Facts, Hosts},
    model::{
        AppGroup, AppKind, AppTable, GpuUse, GroupId, GroupSum, Identity, IoRate, Mono, NetRate,
        ProcClass, ProcId, ProcRow, Ratio, RwRate, Section, SecurityList, Sig, Sum, Why,
        raw::RawTopWindow,
    },
};
use std::{collections::HashMap, sync::Arc};

/// Whether a group counts as an app. A window that is closed and opened again must not make it
/// jump to another part of the list and back.
#[derive(Debug, Default)]
pub(super) struct Presence {
    is_app: bool,
    /// The last reading of the windows that was looked at.
    read: Option<Mono>,
    /// How many readings in a row showed no window.
    without: u32,
}

impl Presence {
    fn look(&mut self, read: Mono, has_window: bool) {
        let is_new = self.read.replace(read) != Some(read);
        if has_window {
            self.is_app = true;
            self.without = 0;
        } else if is_new {
            self.without += 1;
            self.is_app &= self.without < 2;
        }
    }
}

/// What the name of a group was made from.
#[derive(Debug)]
pub(super) struct Source {
    lead: ProcId,
    identity: Option<Arc<Identity>>,
    /// The reading of the services, if some of them run in the process.
    services: Option<Mono>,
}

impl Source {
    fn is_same(&self, other: &Self) -> bool {
        let is_same_identity = match (&self.identity, &other.identity) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (None, None) => true,
            _ => false,
        };
        is_same_identity && self.lead == other.lead && self.services == other.services
    }
}

impl Grouper {
    /// All groups. The rows in `known` have to be complete. `gpu` adds up what several processes
    /// use of the graphics cards.
    pub(crate) fn table(
        &mut self,
        known: &Known<'_>,
        gpu: impl Fn(&[&ProcRow]) -> Sum<GpuUse>,
    ) -> AppTable {
        let checks = Checks {
            facts: &self.facts,
            known,
            hosts: &known.hosts(),
        };
        let mut titles: HashMap<GroupId, Vec<Arc<str>>> = HashMap::new();
        let windows_read = known.windows.map(|(read, windows)| {
            for (id, window) in windows.iter().filter(|(_, window)| makes_an_app(window)) {
                if let Some(member) = self.members.get(id) {
                    titles
                        .entry(member.group)
                        .or_default()
                        .push(window.title.clone());
                }
            }
            read
        });
        let mut rows = Vec::new();
        let mut table = Vec::with_capacity(self.groups.len());
        for (id, group) in &mut self.groups {
            rows.clear();
            rows.extend(group.members.iter().filter_map(|id| known.row(*id)));
            let Some(lead) = rows.first() else {
                continue;
            };
            let is_settled = self
                .members
                .get(&lead.id)
                .is_some_and(|member| member.is_settled);
            let windows = titles.remove(id).unwrap_or_default();
            let has_window = windows_read.map(|read| {
                group.presence.look(read, !windows.is_empty());
                !windows.is_empty()
            });
            let face = group.face(lead, is_settled, &checks);
            let is_closable_kind = matches!(face.kind, AppKind::App | AppKind::Packaged);
            let of_group = [
                Sig::Value(is_closable_kind),
                has_window,
                known_if(is_settled),
            ];
            let of_members = rows.iter().map(|row| checks.may_close(row));
            table.push(AppGroup {
                id: *id,
                key: face.key,
                kind: face.kind,
                title: face.title,
                publisher: face.publisher,
                section: if group.presence.is_app {
                    Section::App
                } else if rows.iter().any(|row| checks.is_windows(row)) {
                    Section::Windows
                } else {
                    Section::Background
                },
                closable: all(of_group.into_iter().chain(of_members)),
                provisional: !is_settled,
                lead: lead.id,
                members: rows.iter().map(|row| row.id).collect(),
                windows,
                sum: sum(&rows, gpu(&rows)),
            });
        }
        table.into()
    }
}

impl Group {
    /// The name changes only with the process that gives it, and with the services in that.
    fn face(&mut self, lead: &ProcRow, is_settled: bool, checks: &Checks<'_>) -> Face {
        let identity = checks.known.identities.get(&lead.id).filter(|_| is_settled);
        let services: Vec<_> = checks.hosts.services(lead.id).collect();
        let read = checks.known.services.value().map(|(read, _)| *read);
        let source = Source {
            lead: lead.id,
            identity: identity.cloned(),
            services: read.filter(|_| !services.is_empty()),
        };
        if let Some((old, face)) = &self.face
            && old.is_same(&source)
        {
            return face.clone();
        }
        let face = Face::of(Lead {
            row: lead,
            identity: identity.map(|identity| &**identity),
            services: &services,
            bond: self.bond.as_ref(),
        });
        self.face.insert((source, face)).1.clone()
    }
}

/// A window with a title that stands for itself: no dialog and no palette.
fn makes_an_app(window: &RawTopWindow) -> bool {
    !window.flags.tool && !window.flags.owned && !window.title.trim().is_empty()
}

/// What is asked about each member.
struct Checks<'a> {
    facts: &'a Facts,
    known: &'a Known<'a>,
    hosts: &'a Hosts<'a>,
}

impl Checks<'_> {
    /// Whether it is a part of Windows. Unknown counts as no.
    fn is_windows(&self, row: &ProcRow) -> bool {
        if row.class != ProcClass::Program {
            return true;
        }
        let Some(identity) = self.known.identities.get(&row.id) else {
            return false;
        };
        let path = identity.path.as_deref();
        let is_in_windows = || path.is_some_and(|path| is_inside(path, &self.facts.system_root));
        identity.core
            || identity.critical == Sig::Value(true)
            || (self.hosts.services(row.id).len() > 0 && is_in_windows())
    }

    /// Whether nothing speaks against closing the windows of this process.
    fn may_close(&self, row: &ProcRow) -> Sig<bool> {
        let is_allowed = row.id != self.facts.own
            && row.class == ProcClass::Program
            && row.session == self.facts.session
            && !same_name(&row.name, "explorer.exe");
        let Some(identity) = self.known.identities.get(&row.id) else {
            return all([Sig::Value(is_allowed), known_if(false)]);
        };
        all([
            Sig::Value(is_allowed && !identity.core),
            identity.same_user,
            identity.elevated.map(|is_elevated| !is_elevated),
            identity.critical.map(|is_critical| !is_critical),
            is_security(self.known.security, identity).map(|is_security| !is_security),
        ])
    }
}

fn is_security(list: Option<&SecurityList>, identity: &Identity) -> Sig<bool> {
    let list = Sig::from_option(list, Why::NotSampledYet);
    // Windows does not say where a protected program lies.
    let path = Sig::from_option(identity.path.as_deref(), Why::AccessDenied);
    list.and_then(|list| path.map(|path| list.covers_program(path)))
}

fn known_if(is_known: bool) -> Sig<bool> {
    Sig::from_option(is_known.then_some(true), Why::NotSampledYet)
}

/// Whether everything is true. One "no" is enough to be sure, whatever else is unknown.
fn all(checks: impl IntoIterator<Item = Sig<bool>>) -> Sig<bool> {
    let mut missing: Option<Why> = None;
    for check in checks {
        match check {
            Sig::Value(true) => {}
            Sig::Value(false) => return Sig::Value(false),
            Sig::Unavailable(why) => {
                missing = Some(missing.map_or(why, |before| before.more_useful(why)));
            }
        }
    }
    missing.map_or(Sig::Value(true), Sig::Unavailable)
}

fn sum(rows: &[&ProcRow], gpu: Sum<GpuUse>) -> GroupSum {
    let bytes = |size: fn(&ProcRow) -> u64| {
        rows.iter()
            .map(|row| size(row))
            .fold(0, u64::saturating_add)
    };
    let count = |number: fn(&ProcRow) -> u32| {
        rows.iter()
            .map(|row| number(row))
            .fold(0, u32::saturating_add)
    };
    let cpu = rows
        .iter()
        .map(|row| row.cpu.map(|cpu| f64::from(cpu.get())));
    let cpu = Sum::of(cpu, |one, other| one + other);
    GroupSum {
        cpu: Sum {
            // Each share is rounded, so all of them together can be a little more than the whole.
            value: cpu.value.and_then(|sum| Ratio::of(sum.min(1.), 1.)),
            partial: cpu.partial,
        },
        ws_private: bytes(|row| row.ws_private),
        commit: bytes(|row| row.commit),
        io: Sum::of(
            rows.iter().map(|row| row.io_rate.map(IoRate::read_write)),
            |one, other| one + other,
        ),
        disk: Sum::of(rows.iter().map(|row| row.disk), |one, other| RwRate {
            read: one.read + other.read,
            write: one.write + other.write,
        }),
        net: Sum::of(rows.iter().map(|row| row.net), |one, other| NetRate {
            rx: one.rx + other.rx,
            tx: one.tx + other.tx,
        }),
        gpu,
        threads: count(|row| row.threads),
        handles: count(|row| row.handles),
    }
}
