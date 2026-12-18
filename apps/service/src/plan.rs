//! What an action would touch. The user sees it before anything happens.

use crate::audit;
use crate::grant::Grant;
use crate::os::{Change, Failure, Listed, Name, Os, Service, SignedIn};
use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use tasklumen_ipc::ids::{EntryId, ProcId};
use tasklumen_ipc::msg::{
    Action, MAX_TARGETS, Refusal, ServiceOp, SessionOp, StartupSource, Target, TargetCheck,
    TargetId, Warning,
};
use tasklumen_ipc::win::sid::Sid;

/// Who wants it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caller {
    pub(crate) user: Sid,
    pub(crate) session: u32,
    /// The service and the client. Neither is ever a target.
    pub(crate) own: [u32; 2],
}

/// A plan, and what is needed to carry it out.
#[derive(Debug)]
pub(crate) struct Prepared<P> {
    /// For the event log.
    pub(crate) action: String,
    /// In the order in which it happens.
    pub(crate) targets: Vec<Target>,
    /// The target that the user has named. The others come with it.
    pub(crate) main: Target,
    pub(crate) work: Work<P>,
}

#[derive(Debug)]
pub(crate) enum Work<P> {
    /// Nothing is touched, also not those targets that would be possible.
    Refused(Refusal),
    Processes {
        change: Change,
        /// Look afterwards whether there are new children.
        is_tree: bool,
        /// Without those that are refused.
        pinned: Vec<(ProcId, P)>,
    },
    /// The last one is the one that the user has named. The others need it.
    Services {
        op: ServiceOp,
        services: Vec<(EntryId, OsString)>,
    },
    Session {
        id: u32,
        op: SessionOp,
        user: SignedIn,
    },
    Startup {
        source: StartupSource,
        id: EntryId,
        name: OsString,
        enabled: bool,
    },
}

impl<P> Prepared<P> {
    /// How many processes it holds.
    pub(crate) fn pinned(&self) -> usize {
        match &self.work {
            Work::Processes { pinned, .. } => pinned.len(),
            _ => 0,
        }
    }
}

/// Finds and checks everything that `action` would touch.
///
/// A refusal is a plan too: it shows what is refused, and why. An error means that there can be no
/// plan at all.
pub(crate) fn prepare<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    action: &Action,
    caller: &Caller,
) -> Result<Prepared<O::Pinned>, Failure> {
    let planner = Planner { os, grant, caller };
    let planned = match *action {
        Action::EndProcess { proc } => planner.process(proc, Change::End),
        Action::EndTree { root } => planner.tree(root),
        Action::Suspend { proc } => planner.process(proc, Change::Suspend),
        Action::Resume { proc } => planner.process(proc, Change::Resume),
        Action::SetPriority { proc, class } => planner.process(proc, Change::Priority(class)),
        Action::SetAffinity { proc, group, mask } => {
            planner.process(proc, Change::Affinity { group, mask })
        }
        Action::SetEfficiency { proc, on } => planner.process(proc, Change::Efficiency(on)),
        Action::Service { id, op } => planner.service(id, op),
        Action::Session { id, op } => planner.session(id, op),
        Action::StartupToggle {
            source,
            id,
            enabled,
        } => planner.startup(source, id, enabled),
    };
    let named = named(action);
    let (targets, work) = match planned {
        Ok(planned) => planned,
        Err(failure @ (Failure::Unsupported | Failure::NoRights)) => return Err(failure),
        Err(Failure::Refused(refusal)) => refused(named, refusal),
        // Something could not be found out.
        Err(Failure::Win32(_) | Failure::TimedOut) => refused(named, Refusal::CheckFailed),
    };
    let main = targets.iter().find(|target| target.what == named);
    Ok(Prepared {
        action: audit::action(action),
        main: main
            .cloned()
            .ok_or(Failure::Refused(Refusal::CheckFailed))?,
        targets,
        work,
    })
}

type Planned<P> = (Vec<Target>, Work<P>);

fn named(action: &Action) -> TargetId {
    match *action {
        Action::EndProcess { proc }
        | Action::EndTree { root: proc }
        | Action::Suspend { proc }
        | Action::Resume { proc }
        | Action::SetPriority { proc, .. }
        | Action::SetAffinity { proc, .. }
        | Action::SetEfficiency { proc, .. } => TargetId::Proc(proc),
        Action::Service { id, .. } => TargetId::Service(id),
        Action::Session { id, .. } => TargetId::Session(id),
        Action::StartupToggle { source, id, .. } => TargetId::Startup(source, id),
    }
}

fn refused<P>(what: TargetId, refusal: Refusal) -> Planned<P> {
    let target = Target {
        what,
        name: Name::default(),
        check: TargetCheck::Refused(refusal),
    };
    (vec![target], Work::Refused(refusal))
}

struct Planner<'a, O: Os> {
    os: &'a O,
    grant: &'a Grant<O::Rights>,
    caller: &'a Caller,
}

impl<O: Os> Planner<'_, O> {
    fn process(&self, id: ProcId, change: Change) -> Result<Planned<O::Pinned>, Failure> {
        let all = self.processes()?;
        let (target, pinned) = self.look(&all, id, change)?;
        let work = match (target.check, pinned) {
            (TargetCheck::Refused(refusal), _) => Work::Refused(refusal),
            (_, pinned) => Work::Processes {
                change,
                is_tree: false,
                pinned: pinned.map(|pinned| (id, pinned)).into_iter().collect(),
            },
        };
        Ok((vec![target], work))
    }

    /// The root first, so that it cannot start new children while the old ones end.
    fn tree(&self, root: ProcId) -> Result<Planned<O::Pinned>, Failure> {
        let change = Change::End;
        let all = self.processes()?;
        let mut targets = Vec::new();
        let mut pinned = Vec::new();
        let mut known = HashSet::from([root]);
        let mut next = VecDeque::from([root]);
        while let Some(id) = next.pop_front() {
            let (target, process) = self.look(&all, id, change)?;
            match (target.check, process) {
                (TargetCheck::Refused(refusal), _) if id == root => {
                    return Ok((vec![target], Work::Refused(refusal)));
                }
                // What a refused process has started is none of our business either.
                (_, None) => {}
                (_, Some(process)) => {
                    pinned.push((id, process));
                    next.extend(children(&all.list, id).filter(|child| known.insert(*child)));
                }
            }
            targets.push(target);
            if known.len() > MAX_TARGETS {
                return Err(Failure::Refused(Refusal::TooMany));
            }
        }
        let work = Work::Processes {
            change,
            is_tree: true,
            pinned,
        };
        Ok((targets, work))
    }

    fn processes(&self) -> Result<Processes, Failure> {
        let list = self.grant.with(|rights| self.os.processes(rights))?;
        let services = self.grant.with(|rights| self.os.services(rights))?;
        Ok(Processes {
            list,
            hosts: services
                .iter()
                .filter_map(|service| service.process)
                .collect(),
        })
    }

    fn look(
        &self,
        all: &Processes,
        id: ProcId,
        change: Change,
    ) -> Result<(Target, Option<O::Pinned>), Failure> {
        let listed = all.list.iter().find(|process| process.id == id);
        let target = |check| Target {
            what: TargetId::Proc(id),
            name: listed
                .map(|process| process.name.clone())
                .unwrap_or_default(),
            check,
        };
        let own = &self.caller.own;
        let pinned = match self
            .grant
            .with(|rights| self.os.pin(rights, id, change, own))
        {
            Ok(pinned) => pinned,
            Err(Failure::Refused(refusal)) => {
                return Ok((target(TargetCheck::Refused(refusal)), None));
            }
            Err(failure) => return Err(failure),
        };
        if listed.is_none() {
            // The user would see a target without a name.
            return Ok((target(TargetCheck::Refused(Refusal::CheckFailed)), None));
        }
        let hosts_services = all.hosts.contains(&id.pid);
        if hosts_services && matches!(change, Change::Suspend | Change::Resume) {
            // Other programs wait for a service, and whoever waits for this one would hang.
            return Ok((target(TargetCheck::Refused(Refusal::HostsServices)), None));
        }
        let user = self
            .grant
            .with(|rights| Ok(self.os.user_of(rights, &pinned)))?;
        let check = match user {
            _ if hosts_services => TargetCheck::Warn(Warning::HostsServices),
            Some(user) if user == self.caller.user => TargetCheck::Ok,
            Some(user) if is_system_account(&user) => TargetCheck::Warn(Warning::SystemAccount),
            _ => TargetCheck::Warn(Warning::OtherUser),
        };
        Ok((target(check), Some(pinned)))
    }

    fn service(&self, id: EntryId, op: ServiceOp) -> Result<Planned<O::Pinned>, Failure> {
        self.grant.with(|rights| {
            let all = self.os.services(rights)?;
            let named = only(all.iter().filter(|service| service.id == id))?;
            let needed_by = match op {
                ServiceOp::Start => Vec::new(),
                ServiceOp::Stop | ServiceOp::Restart => {
                    self.os.running_dependents(rights, &named.name)?
                }
            };
            if needed_by.len() >= MAX_TARGETS {
                return Err(Failure::Refused(Refusal::TooMany));
            }
            let mut services = needed_by
                .iter()
                .map(|name| by_name(&all, name))
                .collect::<Result<Vec<_>, _>>()?;
            services.push(named);

            let mut targets = Vec::with_capacity(services.len());
            let mut refusal = None;
            for service in &services {
                let check = match self.os.check_service(rights, service) {
                    Ok(()) if service.id == id && !needed_by.is_empty() => {
                        TargetCheck::Warn(Warning::HasDependents)
                    }
                    Ok(()) => TargetCheck::Ok,
                    Err(Failure::Refused(reason)) => {
                        refusal.get_or_insert(reason);
                        TargetCheck::Refused(reason)
                    }
                    Err(failure) => return Err(failure),
                };
                targets.push(Target {
                    what: TargetId::Service(service.id),
                    name: service.shown_as.clone(),
                    check,
                });
            }
            let work = match refusal {
                // It cannot stop as long as one of the others runs.
                Some(refusal) => Work::Refused(refusal),
                None => Work::Services {
                    op,
                    services: services
                        .into_iter()
                        .map(|service| (service.id, service.name.clone()))
                        .collect(),
                },
            };
            Ok((targets, work))
        })
    }

    fn session(&self, id: u32, op: SessionOp) -> Result<Planned<O::Pinned>, Failure> {
        // The one of the services.
        if id == 0 {
            return Err(Failure::Refused(Refusal::CoreWindows));
        }
        let user = self.grant.with(|rights| self.os.signed_in(rights, id))?;
        let target = Target {
            what: TargetId::Session(id),
            name: user.name.clone(),
            check: if id == self.caller.session {
                TargetCheck::Ok
            } else {
                TargetCheck::Warn(Warning::OtherUser)
            },
        };
        Ok((vec![target], Work::Session { id, op, user }))
    }

    fn startup(
        &self,
        source: StartupSource,
        id: EntryId,
        enabled: bool,
    ) -> Result<Planned<O::Pinned>, Failure> {
        let all = self
            .grant
            .with(|rights| self.os.startup_entries(rights, source))?;
        let entry = only(all.into_iter().filter(|entry| entry.id == id))?;
        let target = Target {
            what: TargetId::Startup(source, id),
            name: name(&entry.name),
            check: TargetCheck::Ok,
        };
        let work = Work::Startup {
            source,
            id,
            name: entry.name,
            enabled,
        };
        Ok((vec![target], work))
    }
}

struct Processes {
    list: Vec<Listed>,
    /// The processes in which services run.
    hosts: HashSet<u32>,
}

/// Windows keeps the number of the parent for ever, also when it belongs to another process by now.
/// Only what has begun after its parent can be a child.
pub(crate) fn children(list: &[Listed], parent: ProcId) -> impl Iterator<Item = ProcId> + '_ {
    list.iter()
        .filter(move |process| process.parent == parent.pid && process.id.start > parent.start)
        .map(|process| process.id)
}

/// The identifier must mean exactly one entry.
pub(crate) fn only<T>(mut entries: impl Iterator<Item = T>) -> Result<T, Failure> {
    match (entries.next(), entries.next()) {
        (None, _) => Err(Failure::Refused(Refusal::Gone)),
        (Some(entry), None) => Ok(entry),
        (Some(_), Some(_)) => Err(Failure::Refused(Refusal::CheckFailed)),
    }
}

fn by_name<'a>(all: &'a [Service], name: &OsStr) -> Result<&'a Service, Failure> {
    all.iter()
        .find(|service| service.name.eq_ignore_ascii_case(name))
        .ok_or(Failure::Refused(Refusal::CheckFailed))
}

fn name(name: &OsStr) -> Name {
    Name::new(&name.to_string_lossy())
}

/// Accounts in which no person works: those of Windows, and those that belong to one service.
fn is_system_account(user: &Sid) -> bool {
    let user = user.to_string();
    matches!(user.as_str(), "S-1-5-18" | "S-1-5-19" | "S-1-5-20") || user.starts_with("S-1-5-80-")
}
