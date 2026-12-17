//! How a connection gets the approval of an administrator, and how it loses it.

use super::job::Work;
use super::{Answer, ConnId, Hub, Member, State};
use crate::grant::Grant;
use crate::limits::{COMMITS, Rate};
use crate::os::{Os, Presence, SessionChange, later};
use std::sync::Arc;
use std::time::Duration;
use tasklumen_ipc::ids::{GrantRequestId, Mono};
use tasklumen_ipc::msg::{Error, Event, GrantState, Reply, Role};
use tasklumen_ipc::names::event;

/// How long Windows has time to ask an administrator, and he to answer.
const PATIENCE: Duration = Duration::from_secs(120);

pub(super) enum Approval<R> {
    None,
    Pending(Pending),
    Granted(Granted<R>),
}

pub(super) struct Pending {
    request: GrantRequestId,
    until: Mono,
    /// Somebody has approved, and his rights are being fetched. Nobody can approve a second time.
    is_taken: bool,
}

pub(super) struct Granted<R> {
    grant: Arc<Grant<R>>,
    presence: Presence,
    commits: Rate<COMMITS>,
    /// The connection of the administrator, if he is not the user of the client.
    voucher: Option<ConnId>,
}

impl<R> Approval<R> {
    pub(super) fn state(&self) -> GrantState {
        match self {
            Self::None => GrantState::None,
            Self::Pending(_) => GrantState::Pending,
            Self::Granted(granted) => granted.grant.state(),
        }
    }

    /// The approval, if something can be done with it now.
    pub(super) fn active(&self) -> Option<Arc<Grant<R>>> {
        match self {
            Self::Granted(granted) if granted.grant.state() == GrantState::Active => {
                Some(granted.grant.clone())
            }
            _ => None,
        }
    }

    pub(super) fn is_expired(&self, now: Mono) -> bool {
        matches!(self, Self::Pending(pending) if pending.until <= now)
    }

    pub(super) fn allows_commit(&mut self, now: Mono) -> bool {
        match self {
            Self::Granted(granted) => granted.commits.allows(now),
            _ => false,
        }
    }

    /// Windows has refused the rights while they were used.
    pub(super) fn has_failed(&self) -> bool {
        matches!(self, Self::Granted(granted) if granted.grant.has_ended())
    }

    fn is_taken(&self, request: &GrantRequestId) -> bool {
        matches!(self, Self::Pending(pending) if pending.is_taken && pending.request == *request)
    }
}

impl<O: Os> Hub<O> {
    pub(super) fn request_grant(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
    ) -> Result<Answer<O>, Error> {
        let (member, _) = state.member(id).ok_or(Error::Unsupported)?;
        if let Approval::Granted(granted) = &member.approval {
            return Ok(Answer::Reply(Reply::Grant(granted.grant.state())));
        }
        let client = &member.client;
        if !client.is_administrator && !client.is_tasklumen {
            self.refused(state, now, id, Error::ClientNotEligible);
            return Err(Error::ClientNotEligible);
        }
        if member.is_working {
            return Err(Error::Busy);
        }
        let request = self.os.new_request().ok_or(Error::Busy)?;
        // Somebody who has the rights already approves by asking.
        let is_taken = client.is_administrator;
        let work = is_taken.then(|| Work::approve(request, id, client));
        member.approval = Approval::Pending(Pending {
            request,
            until: later(now, PATIENCE),
            is_taken,
        });
        Ok(match work {
            Some(work) => Answer::Work(work),
            None => Answer::Reply(Reply::GrantPending {
                request,
                expires_s: u16::try_from(PATIENCE.as_secs()).unwrap_or(u16::MAX),
            }),
        })
    }

    pub(super) fn inspect_grant(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
        request: &GrantRequestId,
    ) -> Result<Answer<O>, Error> {
        let client = self.find_request(state, now, id, request)?;
        let (member, _) = state.member(client).ok_or(Error::NoSuchRequest)?;
        Ok(Answer::Reply(Reply::GrantTarget {
            client: member.client.id,
            session: member.client.session,
        }))
    }

    pub(super) fn approve(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
        request: &GrantRequestId,
    ) -> Result<Answer<O>, Error> {
        let client = self.find_request(state, now, id, request)?;
        let (approver, _) = state.member(id).ok_or(Error::Unsupported)?;
        // As long as it stands for one approval, it cannot give another one.
        if approver.is_working || approver.vouches_for.is_some() {
            return Err(Error::Busy);
        }
        let work = Work::approve(*request, client, &approver.client);
        let (member, _) = state.member(client).ok_or(Error::NoSuchRequest)?;
        if let Approval::Pending(pending) = &mut member.approval {
            pending.is_taken = true;
        }
        Ok(Answer::Work(work))
    }

    /// Which connection waits for this approval. An administrator in another session is told the
    /// same as if there were none.
    fn find_request(
        &self,
        state: &mut State<O>,
        now: Mono,
        approver: ConnId,
        request: &GrantRequestId,
    ) -> Result<ConnId, Error> {
        let (member, _) = state.member(approver).ok_or(Error::Unsupported)?;
        let session = member.client.session;
        let mut found = Err(Error::NoSuchRequest);
        for (id, connection) in &state.connections {
            let Some(member) = connection
                .member
                .as_ref()
                .filter(|_| !connection.is_closing)
            else {
                continue;
            };
            if let Approval::Pending(pending) = &member.approval
                && pending.request == *request
                && !pending.is_taken
                && member.client.session == session
                && self.os.is_running(&member.client.process)
            {
                found = if pending.until > now {
                    Ok(*id)
                } else {
                    Err(Error::Expired)
                };
            }
        }
        if let Err(error) = found {
            self.refused(state, now, approver, error);
        }
        found
    }

    /// Writes down that somebody has asked for an approval, or has wanted to give one, in vain.
    pub(super) fn refused(&self, state: &mut State<O>, now: Mono, id: ConnId, error: Error) {
        if let Some((member, _)) = state.member(id) {
            let session = member.client.session;
            let record = member.record(event::Event::GrantRefused);
            let record = record.with("reason", format_args!("{error:?}"));
            self.note(state, now, session, record);
        }
    }

    /// The second half of an approval, with the rights of the administrator. `approver` can be the
    /// client himself.
    pub(super) fn grant(
        &self,
        approver: ConnId,
        client: ConnId,
        request: &GrantRequestId,
        rights: Option<O::Rights>,
    ) -> Result<Arc<Grant<O::Rights>>, Error> {
        let now = self.os.now();
        let mut state = self.lock();
        let is_waiting = |member: &Member<O>| member.approval.is_taken(request);
        let (member, _) = state
            .member(client)
            .filter(|(member, _)| is_waiting(member))
            .ok_or(Error::NoSuchRequest)?;
        let user = member.client.user;
        let is_running = self.os.is_running(&member.client.process);
        let administrator = state.member(approver).map(|(member, _)| member.client.user);
        let (rights, administrator) = match (rights, administrator) {
            (Some(rights), Some(administrator)) if is_running => (rights, administrator),
            (rights, _) => {
                // A client who has approved by himself learns it from the answer.
                let tell = approver != client;
                self.end_approval(&mut state, now, client, "the approval has failed", tell);
                let error = match rights {
                    Some(_) => Error::NoSuchRequest,
                    None => Error::NotElevated,
                };
                self.refused(&mut state, now, approver, error);
                return Err(error);
            }
        };
        let grant = Arc::new(Grant::new(rights, administrator));
        // The sign-in of somebody else exists only as long as his program runs.
        let voucher = (administrator != user).then_some(approver);
        if let Some((member, _)) = state.member(client) {
            member.approval = Approval::Granted(Granted {
                grant: grant.clone(),
                presence: Presence::default(),
                commits: Rate::new(),
                voucher,
            });
        }
        if voucher.is_some()
            && let Some((member, _)) = state.member(approver)
        {
            member.vouches_for = Some(client);
        }
        Ok(grant)
    }

    /// The last part of an approval: whether the user can see his session. `presence` was read
    /// after [`Hub::grant`], so what Windows has told since then is newer.
    pub(super) fn begin_grant(
        &self,
        approver: ConnId,
        client: ConnId,
        grant: &Arc<Grant<O::Rights>>,
        presence: Presence,
    ) -> Result<Reply, Error> {
        let now = self.os.now();
        let mut state = self.lock();
        let found = state.member(client).and_then(|(member, mailbox)| {
            let record = member.record(event::Event::Grant);
            match &mut member.approval {
                Approval::Granted(granted) if Arc::ptr_eq(&granted.grant, grant) => {
                    granted.presence = granted.presence.or(presence);
                    grant.set_active(granted.presence.is_here());
                    Some((record, mailbox.clone()))
                }
                _ => None,
            }
        });
        // It is over already.
        let (record, mailbox) = found.ok_or(Error::NoSuchRequest)?;
        self.os.log(record.with("approved by", grant.approver));
        if approver == client {
            return Ok(Reply::Grant(grant.state()));
        }
        mailbox.event(now, &Event::GrantChanged(grant.state()));
        Ok(Reply::Ok)
    }

    /// `tell`: the client does not know it yet.
    pub(super) fn end_approval(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
        why: &str,
        tell: bool,
    ) {
        // Also for a connection that is closing.
        let Some(connection) = state.connections.get_mut(&id) else {
            return;
        };
        let Some(member) = &mut connection.member else {
            return;
        };
        let record = member.record(event::Event::GrantEnded);
        let old = std::mem::replace(&mut member.approval, Approval::None);
        if matches!(old, Approval::None) {
            return;
        }
        member.plans.clear();
        if tell {
            let event = Event::GrantChanged(GrantState::None);
            connection.mailbox.event(now, &event);
        }
        let Approval::Granted(granted) = old else {
            return;
        };
        granted.grant.end();
        let record = record.with("approved by", granted.grant.approver);
        self.os.log(record.with("reason", why));
        if let Some(voucher) = granted.voucher
            && let Some(connection) = state.connections.get_mut(&voucher)
        {
            if let Some(member) = &mut connection.member {
                member.vouches_for = None;
            }
            connection.close(now);
        }
    }

    /// What Windows tells the service about a session.
    pub(crate) fn session_changed(&self, session: u32, change: SessionChange) {
        match change {
            SessionChange::Locked => self.update(session, |now| now.unlocked = Some(false)),
            SessionChange::Unlocked => self.update(session, |now| now.unlocked = Some(true)),
            SessionChange::Disconnected => self.update(session, |now| now.connected = Some(false)),
            SessionChange::Connected => self.update(session, |now| now.connected = Some(true)),
            SessionChange::SignedOut => self.signed_out(session),
        }
    }

    fn update(&self, session: u32, change: impl Fn(&mut Presence)) {
        let now = self.os.now();
        for connection in self.lock().connections.values_mut() {
            let member = connection.member.as_mut();
            let member = member.filter(|member| member.client.session == session);
            if let Some(member) = member
                && let Approval::Granted(granted) = &mut member.approval
            {
                change(&mut granted.presence);
                if granted.grant.set_active(granted.presence.is_here()) {
                    let event = Event::GrantChanged(granted.grant.state());
                    connection.mailbox.event(now, &event);
                }
            }
        }
    }

    fn signed_out(&self, session: u32) {
        let now = self.os.now();
        let mut state = self.lock();
        let members = state.connections.iter().filter(|(_, connection)| {
            let member = connection.member.as_ref();
            member.is_some_and(|member| member.client.session == session)
        });
        let members: Vec<_> = members.map(|(id, _)| *id).collect();
        for id in members {
            self.end_approval(&mut state, now, id, "the user has signed out", true);
        }
    }
}

/// The program behind the question of Windows, and not only somebody who says so.
pub(super) fn is_approver<O: Os>(member: &Member<O>) -> bool {
    member.role == Role::Approver && member.client.is_administrator
}
