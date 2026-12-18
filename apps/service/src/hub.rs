//! All connections, and what each of them may do.
//!
//! One lock protects everything, and nothing under it waits. What can take time is a [`Job`] and
//! runs on a thread of its own.

mod approval;
mod counters;
mod job;
#[cfg(test)]
pub(crate) mod tests;

use crate::audit::{Journal, Record};
use crate::grant::Grant;
use crate::limits::{
    ARRIVALS, CONNECTIONS, OPEN_PLANS, REQUESTS, REST, Rate, SILENCE, SILENT, has_room,
};
use crate::os::Os;
use crate::outbox::Mailbox;
use crate::plan::{Caller, Prepared};
use crate::samples::Subscription;
use approval::{Approval, is_approver};
use job::Work;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::ids::{Mono, PlanId, ProcId};
use tasklumen_ipc::msg::{
    Error, Event, GrantState, Hello, Needs, PROTO, Reply, Request, Role, Streams,
};
use tasklumen_ipc::names::event;
use tasklumen_ipc::win::sid::Sid;

pub(crate) use job::Job;

/// Without clients and without work for this long, the service stops.
const IDLE: Duration = Duration::from_secs(60);
/// How often [`Hub::tick`] wants to be called while there is something to look after.
const TICK: Duration = Duration::from_millis(500);

/// A connection. No number is used twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ConnId(u64);

/// Who has connected. All of it comes from Windows, nothing from the client.
pub(crate) struct Client<P> {
    pub(crate) process: Arc<P>,
    pub(crate) id: ProcId,
    pub(crate) user: Sid,
    pub(crate) session: u32,
    pub(crate) sign_in: u64,
    /// It could do by itself what an administrator can do.
    pub(crate) is_administrator: bool,
    /// Its file is one of the installed programs of Tasklumen.
    pub(crate) is_tasklumen: bool,
}

/// What the thread of a connection does after a request.
pub(crate) enum Step<O: Os> {
    Next,
    /// The client asks too often. Read on after this time.
    Rest(Duration),
    /// Runs on a thread of its own: [`Hub::run`].
    Work(Box<Job<O>>),
}

/// What [`Hub::tick`] wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tick {
    /// Nobody needs the service.
    pub(crate) stop: bool,
    /// When to call it again, if nothing else happens.
    pub(crate) again: Duration,
}

pub(crate) struct Hub<O: Os> {
    os: Arc<O>,
    version: BStr<32>,
    /// The counters that there are at all.
    available: Streams,
    state: Mutex<State<O>>,
}

struct State<O: Os> {
    connections: BTreeMap<ConnId, Connection<O>>,
    last_id: u64,
    arrivals: HashMap<u32, Rate<ARRIVALS>>,
    journal: Journal,
    jobs: usize,
    idle_since: Mono,
    net_until: Option<Mono>,
    is_stopping: bool,
}

struct Connection<O: Os> {
    /// What the pipe says. It only decides whose share is used up.
    session: u32,
    since: Mono,
    mailbox: Arc<Mailbox>,
    /// It still gets what waits for it, and nobody listens to it any more.
    is_closing: bool,
    /// `None`: it has not said anything.
    member: Option<Member<O>>,
}

struct Member<O: Os> {
    client: Client<O::Process>,
    role: Role,
    requests: Rate<REQUESTS>,
    /// One job at a time.
    is_working: bool,
    approval: Approval<O::Rights>,
    /// The connection whose approval ends when this one ends.
    vouches_for: Option<ConnId>,
    plans: Vec<OpenPlan<O::Pinned>>,
    last_plan: u64,
    subscription: Option<Subscription>,
}

struct OpenPlan<P> {
    id: PlanId,
    until: Mono,
    prepared: Prepared<P>,
}

impl<O: Os> Connection<O> {
    fn is_silent(&self) -> bool {
        self.member.is_none() && !self.is_closing
    }

    /// With everything that has been said to the client so far.
    fn close(&mut self, now: Mono) {
        self.is_closing = true;
        self.mailbox.close(now);
    }

    /// Without another word.
    fn abort(&mut self) {
        self.is_closing = true;
        self.mailbox.abort();
    }
}

impl<O: Os> Member<O> {
    fn caller(&self) -> Caller {
        Caller {
            user: self.client.user,
            session: self.client.session,
            own: [std::process::id(), self.client.id.pid],
        }
    }

    /// An entry for the event log about something that this client has asked for.
    fn record(&self, event: event::Event) -> Record {
        let client = &self.client;
        Record::new(event).client(client.id, client.user, client.session)
    }
}

impl<O: Os> State<O> {
    /// The connection, if it is still listened to.
    fn open(&mut self, id: ConnId) -> Option<&mut Connection<O>> {
        self.connections
            .get_mut(&id)
            .filter(|connection| !connection.is_closing)
    }

    fn member(&mut self, id: ConnId) -> Option<(&mut Member<O>, &Arc<Mailbox>)> {
        let connection = self.open(id)?;
        Some((connection.member.as_mut()?, &connection.mailbox))
    }
}

impl<O: Os> Hub<O> {
    pub(crate) fn new(os: Arc<O>, version: BStr<32>, available: Streams) -> Self {
        let state = State {
            connections: BTreeMap::new(),
            last_id: 0,
            arrivals: HashMap::new(),
            journal: Journal::default(),
            jobs: 0,
            idle_since: os.now(),
            net_until: None,
            is_stopping: false,
        };
        Self {
            os,
            version,
            available,
            state: Mutex::new(state),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<O>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes an entry that somebody could cause as often as he likes.
    fn note(&self, state: &mut State<O>, now: Mono, session: u32, record: Record) {
        if let Some(record) = state.journal.note(now, session, record) {
            self.os.log(record);
        }
    }

    /// Somebody has opened the pipe. `None`: close it at once, and do not even look who it is.
    pub(crate) fn arrive(&self, session: u32, mailbox: Arc<Mailbox>) -> Option<ConnId> {
        let now = self.os.now();
        let mut state = self.lock();
        let arrivals = state.arrivals.entry(session).or_insert_with(Rate::new);
        if !arrivals.allows(now) || state.is_stopping || state.connections.len() >= CONNECTIONS {
            return None;
        }
        let mut silent: Vec<_> = state
            .connections
            .values_mut()
            .filter(|other| other.is_silent() && other.session == session)
            .collect();
        // The first one has had the most time.
        if silent.len() >= SILENT
            && let Some(oldest) = silent.first_mut()
        {
            oldest.abort();
        }
        state.last_id = state.last_id.saturating_add(1);
        let id = ConnId(state.last_id);
        let connection = Connection {
            session,
            since: now,
            mailbox,
            is_closing: false,
            member: None,
        };
        state.connections.insert(id, connection);
        Some(id)
    }

    /// The first message of a client, and who he is.
    pub(crate) fn welcome(
        &self,
        id: ConnId,
        client: Client<O::Process>,
        seq: u32,
        request: &Request,
    ) {
        let Request::Hello(Hello { proto, role, .. }) = *request else {
            return self.broke_the_rules(id, "the first message is not a hello");
        };
        let now = self.os.now();
        let mut state = self.lock();
        let new = Member {
            client,
            role,
            requests: Rate::new(),
            is_working: false,
            approval: Approval::None,
            vouches_for: None,
            plans: Vec::new(),
            last_plan: 0,
            subscription: None,
        };
        let others = state.connections.values();
        let same_user = others
            .filter_map(|other| other.member.as_ref())
            .filter(|member| member.client.user == new.client.user);
        let (approvers, normal): (Vec<_>, Vec<_>) = same_user.partition(|one| is_approver(one));
        let has_room = has_room(normal.len(), approvers.len(), is_approver(&new));
        let Some(connection) = state.open(id) else {
            return;
        };
        let error = if proto != PROTO {
            Some(Error::VersionMismatch { need: PROTO })
        } else {
            (!has_room).then_some(Error::Busy)
        };
        if let Some(error) = error {
            connection.mailbox.reply(now, seq, &Reply::Err(error));
            return connection.close(now);
        }
        connection.member = Some(new);
        let hello = Reply::Hello {
            proto: PROTO,
            service_version: self.version.clone(),
            grant: GrantState::None,
        };
        connection.mailbox.reply(now, seq, &hello);
    }

    /// A message that no client of ours sends.
    pub(crate) fn broke_the_rules(&self, id: ConnId, what: impl Display) {
        let now = self.os.now();
        let mut state = self.lock();
        let Some(connection) = state.open(id) else {
            return;
        };
        connection.abort();
        let session = connection.session;
        let event = event::Event::Protocol;
        let record = match &connection.member {
            Some(member) => member.record(event),
            None => Record::new(event).with("session", session),
        };
        self.note(&mut state, now, session, record.with("mistake", what));
    }

    /// Every message after the first one.
    pub(crate) fn receive(&self, id: ConnId, seq: u32, request: &Request) -> Step<O> {
        if let Request::Hello(_) = request {
            self.broke_the_rules(id, "a second hello");
            return Step::Next;
        }
        let now = self.os.now();
        let mut state = self.lock();
        let Some((member, mailbox)) = state.member(id) else {
            return Step::Next;
        };
        let mailbox = mailbox.clone();
        if !member.requests.allows(now) {
            mailbox.reply(now, seq, &Reply::Err(Error::Busy));
            return Step::Rest(REST);
        }
        match self.answer(&mut state, now, id, request) {
            Ok(Answer::Reply(reply)) => mailbox.reply(now, seq, &reply),
            Ok(Answer::Work(work)) => {
                state.jobs = state.jobs.saturating_add(1);
                if let Some((member, _)) = state.member(id) {
                    member.is_working = true;
                }
                return Step::Work(Box::new(Job::new(id, seq, work)));
            }
            Err(error) => mailbox.reply(now, seq, &Reply::Err(error)),
        }
        Step::Next
    }

    fn answer(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
        request: &Request,
    ) -> Result<Answer<O>, Error> {
        let (member, _) = state.member(id).ok_or(Error::Unsupported)?;
        let needs = request.needs();
        if needs == Needs::ElevatedToken && !member.client.is_administrator {
            self.refused(state, now, id, Error::NotElevated);
            return Err(Error::NotElevated);
        }
        if !has(member.role, request) {
            return Err(Error::Unsupported);
        }
        let grant = member.approval.active();
        if needs == Needs::LiveGrant && grant.is_none() {
            return Err(Error::NeedGrant);
        }
        let reply = match (request, grant) {
            (Request::Subscribe { .. } | Request::Unsubscribe, _) => {
                return self.subscribe(state, now, id, request);
            }
            (Request::GrantStatus, _) => Reply::Grant(member.approval.state()),
            (Request::RequestGrant, _) => return self.request_grant(state, now, id),
            (Request::DropGrant, _) => {
                self.end_approval(state, now, id, "the client has given it back", false);
                Reply::Ok
            }
            (Request::InspectGrant { request }, _) => {
                return self.inspect_grant(state, now, id, request);
            }
            (Request::Approve { request }, _) => return self.approve(state, now, id, request),
            (Request::Cancel { plan }, _) => {
                member.take_plan(now, *plan)?;
                Reply::Ok
            }
            (_, None) => return Err(Error::NeedGrant),
            (request, Some(grant)) => {
                return member.work(now, request, grant).map(Answer::Work);
            }
        };
        Ok(Answer::Reply(reply))
    }

    /// The connection is closed, and its thread ends.
    pub(crate) fn left(&self, id: ConnId) {
        let now = self.os.now();
        let mut state = self.lock();
        self.end_approval(&mut state, now, id, "the connection has ended", false);
        let Some(connection) = state.connections.remove(&id) else {
            return;
        };
        state.idle_since = now;
        let Some(member) = connection.member else {
            return;
        };
        if let Some(client) = member.vouches_for {
            let why = "the connection of the administrator has ended";
            self.end_approval(&mut state, now, client, why, true);
        }
        if let Some(subscription) = member.subscription {
            state.rest_net(now, subscription.streams);
            self.os.wake_sampler();
        }
    }

    /// Looks for everything that is over.
    pub(crate) fn tick(&self) -> Tick {
        let now = self.os.now();
        let mut state = self.lock();
        let mut expired = Vec::new();
        for (id, connection) in &mut state.connections {
            let is_late = connection.is_silent() && now.since(connection.since) >= SILENCE;
            if is_late || connection.mailbox.is_overdue(now) {
                connection.abort();
            }
            if let Some(member) = &mut connection.member {
                member.plans.retain(|plan| plan.until > now);
                if member.approval.is_expired(now) {
                    expired.push(*id);
                }
            }
        }
        for id in expired {
            self.end_approval(&mut state, now, id, "nobody has approved in time", true);
        }
        state
            .arrivals
            .retain(|_, arrivals| !arrivals.is_unused(now));
        for record in state.journal.rest(now) {
            self.os.log(record);
        }

        if !state.connections.is_empty() || state.jobs > 0 {
            state.idle_since = now;
            return Tick {
                stop: false,
                again: TICK,
            };
        }
        let idle = now.since(state.idle_since);
        let again = IDLE.saturating_sub(idle);
        Tick {
            stop: again.is_zero(),
            again: if state.arrivals.is_empty() && state.journal.is_empty() {
                again
            } else {
                again.min(TICK)
            },
        }
    }

    /// The service ends. Every client is told, and nobody new is let in.
    pub(crate) fn stop(&self) {
        let now = self.os.now();
        let mut state = self.lock();
        state.is_stopping = true;
        let all: Vec<_> = state.connections.keys().copied().collect();
        for id in all {
            self.end_approval(&mut state, now, id, "the service stops", false);
            let Some(connection) = state.open(id) else {
                continue;
            };
            if connection.member.is_some() {
                connection.mailbox.event(now, &Event::Stopping);
                connection.close(now);
            } else {
                // Nobody knows yet who it is, so nothing is said.
                connection.abort();
            }
        }
    }

    /// Every connection has ended, and nothing is being done any more.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        let state = self.lock();
        state.connections.is_empty() && state.jobs == 0
    }

    /// Ends the connections of those who do not read what they were told.
    pub(crate) fn abort_all(&self) {
        for connection in self.lock().connections.values_mut() {
            connection.abort();
        }
    }
}

enum Answer<O: Os> {
    Reply(Reply),
    Work(Work<O>),
}

/// What a role has at all. It is the client himself who says which role he has, so this only takes
/// something away.
fn has(role: Role, request: &Request) -> bool {
    match request {
        Request::InspectGrant { .. } | Request::Approve { .. } => role == Role::Approver,
        Request::RequestGrant => matches!(role, Role::Ui | Role::Cli),
        _ => role != Role::Approver,
    }
}

impl<O: Os> Member<O> {
    /// For requests that take time and need an approval.
    fn work(
        &mut self,
        now: Mono,
        request: &Request,
        grant: Arc<Grant<O::Rights>>,
    ) -> Result<Work<O>, Error> {
        if self.is_working {
            return Err(Error::Busy);
        }
        let caller = self.caller();
        Ok(match request {
            Request::Details { proc } => Work::Details { grant, proc: *proc },
            Request::Handles { proc, after } => Work::Handles {
                grant,
                proc: *proc,
                after: *after,
            },
            Request::Prepare { action } => {
                if self.plans.len() >= OPEN_PLANS {
                    return Err(Error::Busy);
                }
                Work::Prepare {
                    grant,
                    action: action.clone(),
                    caller,
                }
            }
            Request::Commit { plan } => {
                if !self.approval.allows_commit(now) {
                    return Err(Error::Busy);
                }
                Work::Commit {
                    grant,
                    plan: self.take_plan(now, *plan)?,
                    session: self.client.session,
                    record: self.record(event::Event::Action),
                }
            }
            _ => return Err(Error::Unsupported),
        })
    }

    /// A plan is good for one time.
    fn take_plan(&mut self, now: Mono, id: PlanId) -> Result<Prepared<O::Pinned>, Error> {
        let place = self.plans.iter().position(|plan| plan.id == id);
        let Some(place) = place else {
            // The numbers count up, so this one has existed.
            let was_there = (1..=self.last_plan).contains(&id.0);
            return Err(if was_there {
                Error::Expired
            } else {
                Error::NoSuchRequest
            });
        };
        let plan = self.plans.swap_remove(place);
        if plan.until <= now {
            return Err(Error::Expired);
        }
        Ok(plan.prepared)
    }
}
