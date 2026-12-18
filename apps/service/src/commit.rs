//! Does what a plan says, and nothing else.
//!
//! The approval is checked again before every single step, because the user can lock his session or
//! sign out at any moment.

use crate::grant::Grant;
use crate::os::{Change, Failure, Os};
use crate::plan::{Prepared, Work, children, only};
use std::collections::HashSet;
use std::ffi::OsString;
use std::time::Duration;
use tasklumen_ipc::ids::{EntryId, ProcId};
use tasklumen_ipc::msg::{Outcome, Refusal, ServiceOp, Target, TargetId, TargetResult};

/// How long processes may take to end, all of them together.
const END: Duration = Duration::from_secs(2);

/// `ERROR_DEPENDENT_SERVICES_RUNNING`. For services that were not stopped because one that needs
/// them still runs.
const NEEDED: u32 = 1051;

/// An error means that nothing was done.
pub(crate) fn commit<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    plan: Prepared<O::Pinned>,
) -> Result<Vec<TargetResult>, Failure> {
    // Without an approval the answer is the same for all targets.
    grant.with(|_| Ok(()))?;
    let one = |done: Result<(), Failure>| vec![result(plan.main.what, done)];
    match plan.work {
        Work::Refused(refusal) => Err(Failure::Refused(refusal)),
        Work::Processes {
            change,
            is_tree,
            pinned,
        } => {
            let mut results = processes(os, grant, change, &pinned);
            if is_tree {
                results.extend(late_children(os, grant, &plan.targets, &pinned));
            }
            Ok(results)
        }
        Work::Services { op, services } => {
            check_services(os, grant, op, &services)?;
            Ok(change_services(os, grant, op, &services))
        }
        Work::Session { id, op, user } => {
            let now = grant.with(|rights| os.signed_in(rights, id))?;
            if now != user {
                return Err(Failure::Refused(Refusal::IdentityChanged));
            }
            Ok(one(grant.with(|rights| os.change_session(rights, id, op))))
        }
        Work::Startup {
            source,
            id,
            name,
            enabled,
        } => {
            let all = grant.with(|rights| os.startup_entries(rights, source))?;
            let entry = only(all.into_iter().filter(|entry| entry.id == id))?;
            if entry.name != name {
                return Err(Failure::Refused(Refusal::IdentityChanged));
            }
            Ok(one(grant.with(|rights| {
                os.set_startup_entry(rights, source, &name, enabled)
            })))
        }
    }
}

fn result(what: TargetId, done: Result<(), Failure>) -> TargetResult {
    TargetResult {
        what,
        outcome: done.map_or_else(Failure::outcome, |()| Outcome::Done),
    }
}

fn processes<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    change: Change,
    pinned: &[(ProcId, O::Pinned)],
) -> Vec<TargetResult> {
    let mut done: Vec<_> = pinned
        .iter()
        .map(|(_, process)| {
            grant.with(|rights| {
                os.check_again(rights, process)?;
                os.change(rights, process, change)
            })
        })
        .collect();
    if change == Change::End {
        // Windows has accepted it. Now they need a moment, and they can take it at the same time.
        let asked: Vec<_> = pinned
            .iter()
            .zip(&done)
            .filter_map(|((_, process), done)| done.is_ok().then_some(process))
            .collect();
        let mut ended = os.wait_for_end(&asked, END).into_iter();
        for done in done.iter_mut().filter(|done| done.is_ok()) {
            if ended.next() != Some(true) {
                *done = Err(Failure::TimedOut);
            }
        }
    }
    let ids = pinned.iter().map(|(id, _)| TargetId::Proc(*id));
    ids.zip(done).map(|(id, done)| result(id, done)).collect()
}

/// Children that were started after the plan was made. The user has not seen them, so they are not
/// touched, and he learns that they are there.
fn late_children<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    planned: &[Target],
    pinned: &[(ProcId, O::Pinned)],
) -> Vec<TargetResult> {
    let Ok(list) = grant.with(|rights| os.processes(rights)) else {
        return Vec::new();
    };
    let planned: HashSet<_> = planned.iter().map(|target| target.what).collect();
    pinned
        .iter()
        .flat_map(|(parent, _)| children(&list, *parent))
        .map(TargetId::Proc)
        .filter(|child| !planned.contains(child))
        .map(|child| result(child, Err(Failure::Refused(Refusal::CheckFailed))))
        .collect()
}

/// Nothing is stopped if anything is different from what the user has seen.
fn check_services<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    op: ServiceOp,
    services: &[(EntryId, OsString)],
) -> Result<(), Failure> {
    let changed = Failure::Refused(Refusal::IdentityChanged);
    grant.with(|rights| {
        let all = os.services(rights)?;
        for (id, name) in services {
            let service = only(all.iter().filter(|service| service.id == *id))?;
            if service.name != *name {
                return Err(changed);
            }
            os.check_service(rights, service)?;
        }
        let (Some(((_, named), needed_by)), ServiceOp::Stop | ServiceOp::Restart) =
            (services.split_last(), op)
        else {
            return Ok(());
        };
        let now = os.running_dependents(rights, named)?;
        let is_same = now.iter().eq(needed_by.iter().map(|(_, name)| name));
        if is_same { Ok(()) } else { Err(changed) }
    })
}

fn change_services<O: Os>(
    os: &O,
    grant: &Grant<O::Rights>,
    op: ServiceOp,
    services: &[(EntryId, OsString)],
) -> Vec<TargetResult> {
    let mut done = Vec::with_capacity(services.len());
    let mut can_go_on = true;
    for (_, name) in services {
        let step = match op {
            ServiceOp::Start => grant.with(|rights| os.start_service(rights, name)),
            ServiceOp::Stop | ServiceOp::Restart if can_go_on => {
                grant.with(|rights| os.stop_service(rights, name))
            }
            ServiceOp::Stop | ServiceOp::Restart => Err(Failure::Win32(NEEDED)),
        };
        can_go_on &= matches!(step, Ok(()) | Err(Failure::Refused(Refusal::Gone)));
        done.push(step);
    }
    if op == ServiceOp::Restart {
        // Exactly what was stopped here, and the last one first: the others need it.
        for ((_, name), done) in services.iter().zip(&mut done).rev() {
            if done.is_ok() {
                *done = grant.put_back(|rights| os.start_service(rights, name));
            }
        }
    }
    let ids = services.iter().map(|(id, _)| TargetId::Service(*id));
    ids.zip(done).map(|(id, done)| result(id, done)).collect()
}
