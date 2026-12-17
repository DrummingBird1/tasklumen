//! Windows, as the rest of the service sees it.

use super::accounts::Accounts;
use super::log::Log;
use super::process::{self, Pinned};
use super::rights::Rights;
use super::risky::Risky;
use super::{details, handles, services, sessions, startup};
use crate::audit::Record;
use crate::os::{Change, Failure, Listed, Os, Presence, Service, SignedIn, StartupEntry};
use crate::probe::Probe;
use std::ffi::{OsStr, OsString};
use std::sync::Arc;
use std::time::Duration;
use tasklumen_ipc::ids::{GrantRequestId, Mono, ProcId};
use tasklumen_ipc::msg::{ProcDetails, Refusal, Reply, SessionOp, StartupSource};
use tasklumen_ipc::win::error::Result as WinResult;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::sid::Sid;
use tasklumen_ipc::win::{clock, random};

pub(super) struct System<P> {
    pub(super) probe: P,
    pub(super) log: Arc<Log>,
    /// Set when somebody wants other counters.
    pub(super) counters: Event,
    accounts: Accounts,
    names_of_handles: Risky,
}

impl<P> System<P> {
    pub(super) fn new(probe: P, log: Arc<Log>) -> WinResult<Self> {
        Ok(Self {
            probe,
            log,
            counters: Event::unnamed()?,
            accounts: Accounts::default(),
            names_of_handles: Risky::default(),
        })
    }
}

impl<P: Probe> Os for System<P> {
    type Process = Process;
    type Rights = Rights;
    type Pinned = Pinned;

    fn now(&self) -> Mono {
        clock::now()
    }

    fn new_request(&self) -> Option<GrantRequestId> {
        random::bytes().ok().map(GrantRequestId)
    }

    fn is_running(&self, process: &Process) -> bool {
        process.is_running().unwrap_or(false)
    }

    fn presence(&self, session: u32) -> Presence {
        sessions::presence(session)
    }

    fn rights_of(&self, process: &Process, sign_in: u64) -> Option<Rights> {
        Rights::of(process, sign_in).ok()
    }

    fn log(&self, record: Record) {
        self.log.push(record);
    }

    fn wake_sampler(&self) {
        // It fails only if the handle were wrong, and then the service ends by itself.
        let _ = self.counters.set();
    }

    fn details(&self, rights: &Rights, process: ProcId) -> Result<ProcDetails, Failure> {
        let (mut details, user) = rights.act(|| details::read(process))?;
        details.user = user.map(|user| self.accounts.name_of(user));
        Ok(details)
    }

    fn handles(&self, rights: &Rights, process: ProcId, after: u32) -> Result<Reply, Failure> {
        handles::page(&self.names_of_handles, rights, process, after)
    }

    fn processes(&self, rights: &Rights) -> Result<Vec<Listed>, Failure> {
        rights.act(|| self.probe.processes().map_err(Failure::Refused))
    }

    fn pin(
        &self,
        rights: &Rights,
        process: ProcId,
        change: Change,
        own: &[u32],
    ) -> Result<Pinned, Failure> {
        rights.act(|| process::pin(&self.probe, process, change, own))
    }

    fn user_of(&self, rights: &Rights, process: &Pinned) -> Option<Sid> {
        let gone = Failure::Refused(Refusal::CheckFailed);
        rights.act(|| process::user_of(process).ok_or(gone)).ok()
    }

    fn check_again(&self, rights: &Rights, process: &Pinned) -> Result<(), Failure> {
        rights.act(|| process::check_again(&self.probe, process))
    }

    fn change(&self, rights: &Rights, process: &Pinned, change: Change) -> Result<(), Failure> {
        rights.act(|| process::change(&self.probe, process, change))
    }

    fn wait_for_end(&self, processes: &[&Pinned], time: Duration) -> Vec<bool> {
        process::wait_for_end(processes, time)
    }

    fn services(&self, rights: &Rights) -> Result<Vec<Service>, Failure> {
        rights.act(|| self.probe.services().map_err(Failure::Refused))
    }

    fn check_service(&self, rights: &Rights, service: &Service) -> Result<(), Failure> {
        rights.act(|| self.probe.check_service(service).map_err(Failure::Refused))
    }

    fn running_dependents(
        &self,
        rights: &Rights,
        service: &OsStr,
    ) -> Result<Vec<OsString>, Failure> {
        rights.act(|| services::running_dependents(service))
    }

    fn stop_service(&self, rights: &Rights, service: &OsStr) -> Result<(), Failure> {
        rights.act(|| services::stop(service))
    }

    fn start_service(&self, rights: &Rights, service: &OsStr) -> Result<(), Failure> {
        rights.act(|| services::start(service))
    }

    fn signed_in(&self, rights: &Rights, session: u32) -> Result<SignedIn, Failure> {
        rights.act(|| sessions::signed_in(session))
    }

    fn change_session(&self, rights: &Rights, session: u32, op: SessionOp) -> Result<(), Failure> {
        rights.act(|| sessions::change(session, op))
    }

    fn startup_entries(
        &self,
        rights: &Rights,
        source: StartupSource,
    ) -> Result<Vec<StartupEntry>, Failure> {
        rights.act(|| self.probe.startup_entries(source).map_err(Failure::Refused))
    }

    fn set_startup_entry(
        &self,
        rights: &Rights,
        source: StartupSource,
        name: &OsStr,
        enabled: bool,
    ) -> Result<(), Failure> {
        let machine = Hive::machine();
        rights.act(|| startup::set(&machine, source, name, enabled, clock::unix_now()))
    }
}
