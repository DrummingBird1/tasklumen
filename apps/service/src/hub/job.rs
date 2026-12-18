//! What takes time. It is done outside the lock, on a thread of its own.

use super::approval::is_approver;
use super::{Client, ConnId, Hub, OpenPlan};
use crate::audit::{self, Record};
use crate::commit::commit;
use crate::grant::Grant;
use crate::limits::PINNED;
use crate::os::{Failure, Os, later};
use crate::plan::{self, Caller, Prepared, prepare};
use std::sync::Arc;
use std::time::Duration;
use tasklumen_ipc::bounded::BVec;
use tasklumen_ipc::ids::{GrantRequestId, PlanId, ProcId};
use tasklumen_ipc::msg::{Action, Error, Plan, Reply};
use tasklumen_ipc::names::event::Event;

/// How long the user has time to look at a plan.
const PLAN: Duration = Duration::from_secs(60);

pub(crate) struct Job<O: Os> {
    connection: ConnId,
    /// The request that it answers.
    seq: u32,
    work: Work<O>,
}

pub(super) enum Work<O: Os> {
    Approve {
        request: GrantRequestId,
        /// Who gets the approval.
        client: ConnId,
        /// The one of both.
        session: u32,
        /// The program that has administrator rights, and its sign-in.
        administrator: Arc<O::Process>,
        sign_in: u64,
    },
    Details {
        grant: Arc<Grant<O::Rights>>,
        proc: ProcId,
    },
    Handles {
        grant: Arc<Grant<O::Rights>>,
        proc: ProcId,
        after: u32,
    },
    Prepare {
        grant: Arc<Grant<O::Rights>>,
        action: Action,
        caller: Caller,
    },
    Commit {
        grant: Arc<Grant<O::Rights>>,
        plan: Prepared<O::Pinned>,
        session: u32,
        /// Who has asked. What comes out of it is added.
        record: Record,
    },
}

impl<O: Os> Work<O> {
    pub(super) fn approve(
        request: GrantRequestId,
        client: ConnId,
        administrator: &Client<O::Process>,
    ) -> Self {
        Self::Approve {
            request,
            client,
            session: administrator.session,
            administrator: administrator.process.clone(),
            sign_in: administrator.sign_in,
        }
    }
}

impl<O: Os> Job<O> {
    pub(super) fn new(connection: ConnId, seq: u32, work: Work<O>) -> Self {
        Self {
            connection,
            seq,
            work,
        }
    }

    /// For [`Hub::give_up`].
    pub(crate) fn answers(&self) -> (ConnId, u32) {
        (self.connection, self.seq)
    }
}

impl<O: Os> Hub<O> {
    /// Does the work and answers. That can take long, and the connection can end meanwhile.
    pub(crate) fn run(&self, job: Job<O>) {
        let id = job.connection;
        let reply = match job.work {
            Work::Approve {
                request,
                client,
                session,
                administrator,
                sign_in,
            } => {
                let rights = self.os.rights_of(&administrator, sign_in);
                self.grant(id, client, &request, rights).and_then(|grant| {
                    let presence = self.os.presence(session);
                    self.begin_grant(id, client, &grant, presence)
                })
            }
            Work::Details { grant, proc } => grant
                .with(|rights| self.os.details(rights, proc))
                .map(Reply::Details)
                .map_err(Failure::error),
            Work::Handles { grant, proc, after } => grant
                .with(|rights| self.os.handles(rights, proc, after))
                .map_err(Failure::error),
            Work::Prepare {
                grant,
                action,
                caller,
            } => prepare(&*self.os, &grant, &action, &caller)
                .map_err(Failure::error)
                .and_then(|plan| self.keep(id, plan)),
            Work::Commit {
                grant,
                plan,
                session,
                record,
            } => self.commit(&grant, plan, session, record),
        };
        self.finish(id, job.seq, &reply.unwrap_or_else(Reply::Err));
    }

    /// For a job that could not begin, because Windows had no thread for it. What it would have
    /// used up is lost: a plan, or a request for an approval, which ends by itself.
    pub(crate) fn give_up(&self, id: ConnId, seq: u32) {
        self.finish(id, seq, &Reply::Err(Error::Busy));
    }

    /// Keeps a plan until the client commits it, gives it back, or waits too long.
    fn keep(&self, id: ConnId, prepared: Prepared<O::Pinned>) -> Result<Reply, Error> {
        let now = self.os.now();
        let mut state = self.lock();
        let (member, _) = state.member(id).ok_or(Error::NeedGrant)?;
        if member.approval.active().is_none() {
            return Err(Error::NeedGrant);
        }
        let held = member.plans.iter().map(|plan| plan.prepared.pinned());
        if held.fold(prepared.pinned(), usize::saturating_add) > PINNED {
            return Err(Error::Busy);
        }
        let targets = BVec::try_from(prepared.targets.clone());
        // Who makes plans keeps to this limit too.
        let targets = targets.map_err(|_| Error::Busy)?;
        member.last_plan = member.last_plan.saturating_add(1);
        let plan = Plan {
            id: PlanId(member.last_plan),
            targets,
            expires_s: u16::try_from(PLAN.as_secs()).unwrap_or(u16::MAX),
        };
        let refused = match prepared.work {
            plan::Work::Refused(refusal) => {
                let record = member.record(Event::ActionRefused);
                let record = record.with("action", &prepared.action);
                let record = record.target(&prepared.main);
                Some(record.with("reason", format_args!("{refusal:?}")))
            }
            _ => None,
        };
        let session = member.client.session;
        member.plans.push(OpenPlan {
            id: plan.id,
            until: later(now, PLAN),
            prepared,
        });
        if let Some(record) = refused {
            self.note(&mut state, now, session, record);
        }
        Ok(Reply::Plan(plan))
    }

    fn commit(
        &self,
        grant: &Grant<O::Rights>,
        plan: Prepared<O::Pinned>,
        session: u32,
        record: Record,
    ) -> Result<Reply, Error> {
        let record = record
            .with("approved by", grant.approver)
            .with("action", &plan.action)
            .target(&plan.main);
        match commit(&*self.os, grant, plan) {
            Ok(results) => {
                let record = record.with("result", audit::results(&results));
                self.os.log(record);
                let results = BVec::first_of(results);
                Ok(Reply::Done { results })
            }
            Err(failure) => {
                let error = failure.error();
                let record = Record {
                    event: Event::ActionRefused,
                    ..record.with("reason", format_args!("{error:?}"))
                };
                let now = self.os.now();
                self.note(&mut self.lock(), now, session, record);
                Err(error)
            }
        }
    }

    fn finish(&self, id: ConnId, seq: u32, reply: &Reply) {
        let now = self.os.now();
        let mut state = self.lock();
        state.jobs = state.jobs.saturating_sub(1);
        state.idle_since = now;
        let Some((member, mailbox)) = state.member(id) else {
            return;
        };
        member.is_working = false;
        mailbox.reply(now, seq, reply);
        // Whoever has approved something for his own program is not needed any more. An
        // administrator who is somebody else stays, because the approval lasts only as long as his
        // program. He learns from the end of the connection that it is over.
        let is_done = is_approver(member) && *reply == Reply::Ok && member.vouches_for.is_none();
        let has_failed = member.approval.has_failed();
        if is_done && let Some(connection) = state.open(id) {
            connection.close(now);
        }
        if has_failed {
            let why = "Windows does not accept the rights any more";
            self.end_approval(&mut state, now, id, why, true);
        }
    }
}
