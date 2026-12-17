//! Everything that the service wants from Windows.
//!
//! What decides is written against [`Os`] and never calls Windows itself. So a test can say what
//! Windows answers, and can let something happen in the middle of an action.

use crate::audit::Record;
use std::ffi::{OsStr, OsString};
use std::time::Duration;
use tasklumen_ipc::bounded::Text;
use tasklumen_ipc::ids::{EntryId, GrantRequestId, Mono, ProcId};
use tasklumen_ipc::msg::{
    Error, Outcome, Priority, ProcDetails, Refusal, Reply, SessionOp, StartupSource,
};
use tasklumen_ipc::win::sid::Sid;

/// What a target is called on the screen. It never says which one is meant.
pub(crate) type Name = Text<768>;

pub(crate) trait Os: Send + Sync + 'static {
    /// The program of a client. As long as we have it, its number belongs to nobody else.
    type Process: Send + Sync + 'static;
    /// The rights of the administrator who has approved. Everything that is done for a client asks
    /// for them, so nothing of it can be done without an approval.
    type Rights: Send + Sync + 'static;
    /// A process that has passed all checks for one kind of change. As long as we have it, its
    /// number belongs to nobody else.
    type Pinned: Send + 'static;

    fn now(&self) -> Mono;

    /// A name for a request that nobody can guess. `None`: Windows has no random numbers.
    fn new_request(&self) -> Option<GrantRequestId>;

    /// An error counts as "no".
    fn is_running(&self, process: &Self::Process) -> bool;

    fn presence(&self, session: u32) -> Presence;

    /// The rights of a program that has administrator rights. `sign_in` is what the pipe says
    /// about its user, and must be the same.
    fn rights_of(&self, process: &Self::Process, sign_in: u64) -> Option<Self::Rights>;

    /// Never waits.
    fn log(&self, record: Record);

    /// Somebody wants other counters than before.
    fn wake_sampler(&self);

    fn details(&self, rights: &Self::Rights, process: ProcId) -> Result<ProcDetails, Failure>;

    /// One page, as [`Reply::Handles`].
    fn handles(&self, rights: &Self::Rights, process: ProcId, after: u32)
    -> Result<Reply, Failure>;

    fn processes(&self, rights: &Self::Rights) -> Result<Vec<Listed>, Failure>;

    /// Checks a process and holds it. `own` are the processes that are never a target.
    fn pin(
        &self,
        rights: &Self::Rights,
        process: ProcId,
        change: Change,
        own: &[u32],
    ) -> Result<Self::Pinned, Failure>;

    /// `None`: it is not known.
    fn user_of(&self, rights: &Self::Rights, process: &Self::Pinned) -> Option<Sid>;

    /// The checks whose answer may have changed since [`Os::pin`]. A process that has ended is
    /// [`Refusal::Gone`].
    fn check_again(&self, rights: &Self::Rights, process: &Self::Pinned) -> Result<(), Failure>;

    /// Does it. The end of a process comes later: see [`Os::wait_for_end`].
    fn change(
        &self,
        rights: &Self::Rights,
        process: &Self::Pinned,
        change: Change,
    ) -> Result<(), Failure>;

    /// Waits for all of them together, and says which ones have ended.
    fn wait_for_end(&self, processes: &[&Self::Pinned], time: Duration) -> Vec<bool>;

    fn services(&self, rights: &Self::Rights) -> Result<Vec<Service>, Failure>;

    fn check_service(&self, rights: &Self::Rights, service: &Service) -> Result<(), Failure>;

    /// The names of the services that run and need this one, in the order in which Windows wants
    /// them to stop.
    fn running_dependents(
        &self,
        rights: &Self::Rights,
        service: &OsStr,
    ) -> Result<Vec<OsString>, Failure>;

    /// Returns when it has stopped. One that does not run is [`Refusal::Gone`].
    fn stop_service(&self, rights: &Self::Rights, service: &OsStr) -> Result<(), Failure>;

    /// Returns when it runs, also if it did before.
    fn start_service(&self, rights: &Self::Rights, service: &OsStr) -> Result<(), Failure>;

    /// Who uses this session. Nobody is [`Refusal::Gone`].
    fn signed_in(&self, rights: &Self::Rights, session: u32) -> Result<SignedIn, Failure>;

    fn change_session(
        &self,
        rights: &Self::Rights,
        session: u32,
        op: SessionOp,
    ) -> Result<(), Failure>;

    fn startup_entries(
        &self,
        rights: &Self::Rights,
        source: StartupSource,
    ) -> Result<Vec<StartupEntry>, Failure>;

    fn set_startup_entry(
        &self,
        rights: &Self::Rights,
        source: StartupSource,
        name: &OsStr,
        enabled: bool,
    ) -> Result<(), Failure>;
}

/// What can be done to a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    End,
    Suspend,
    Resume,
    Priority(Priority),
    Affinity { group: u16, mask: u64 },
    Efficiency(bool),
}

/// Why something was not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Refused(Refusal),
    /// What Windows said.
    Win32(u32),
    TimedOut,
    /// This version of Windows or this PC does not have it.
    Unsupported,
    /// The rights of the administrator cannot be used, or not any more.
    NoRights,
}

impl Failure {
    /// For one target among others.
    pub(crate) fn outcome(self) -> Outcome {
        match self {
            Self::Refused(Refusal::Gone) => Outcome::AlreadyGone,
            Self::Refused(refusal) => Outcome::Refused(refusal),
            Self::Win32(code) => Outcome::Win32(code),
            Self::TimedOut => Outcome::TimedOut,
            Self::Unsupported => Outcome::Refused(Refusal::CheckFailed),
            Self::NoRights => Outcome::Refused(Refusal::NotAllowedByAcl),
        }
    }

    /// For a whole request.
    pub(crate) fn error(self) -> Error {
        match self {
            Self::Refused(refusal) => Error::Refused(refusal),
            Self::Win32(_) | Self::TimedOut => Error::Refused(Refusal::CheckFailed),
            Self::Unsupported => Error::Unsupported,
            Self::NoRights => Error::NeedGrant,
        }
    }
}

/// Whether the user of a session can see what is done in his name. What is not known counts as
/// "no".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Presence {
    pub(crate) unlocked: Option<bool>,
    pub(crate) connected: Option<bool>,
}

impl Presence {
    pub(crate) const HERE: Self = Self {
        unlocked: Some(true),
        connected: Some(true),
    };

    pub(crate) fn is_here(self) -> bool {
        self == Self::HERE
    }

    /// What is known already is newer than `other`.
    pub(crate) fn or(self, other: Self) -> Self {
        Self {
            unlocked: self.unlocked.or(other.unlocked),
            connected: self.connected.or(other.connected),
        }
    }
}

/// What Windows tells about a session while we run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionChange {
    Locked,
    Unlocked,
    Connected,
    Disconnected,
    SignedOut,
}

/// A process in the list of Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) id: ProcId,
    /// The number of the one that started it. By now it may belong to somebody else.
    pub(crate) parent: u32,
    pub(crate) name: Name,
}

/// A service in the list of Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Service {
    pub(crate) id: EntryId,
    /// The name under which Windows knows it.
    pub(crate) name: OsString,
    pub(crate) shown_as: Name,
    /// The process that it runs in. `None`: it does not run.
    pub(crate) process: Option<u32>,
}

/// A program that starts for every user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartupEntry {
    pub(crate) id: EntryId,
    /// The name of the value in the registry, or of the file.
    pub(crate) name: OsString,
}

/// Who uses a session, and since when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SignedIn {
    pub(crate) name: Name,
    /// In 100 ns since 1601.
    pub(crate) since: i64,
}

/// A moment after which something is over.
pub(crate) fn later(now: Mono, time: Duration) -> Mono {
    let time = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    Mono(now.0.saturating_add(time))
}
