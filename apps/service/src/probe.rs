//! What the service needs from the crate that reads processes, services and counters.
//!
//! The app reads the same things through the same crate. So both mean the same entry when they say
//! the same [`EntryId`](tasklumen_ipc::ids::EntryId), and there is only one place that knows which
//! processes must not be touched.

use crate::os::{Failure, Listed, Service, StartupEntry};
use tasklumen_ipc::ids::{Mono, ProcId};
use tasklumen_ipc::msg::{ExtraProc, Refusal, StartupSource, Streams};
use tasklumen_ipc::win::process::Process;

/// For which kind of change a process is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rights {
    Terminate,
    SuspendResume,
    /// Priority, processors and efficiency mode.
    SetInformation,
}

/// Everything except the counters is called on a thread that has the rights of the administrator
/// who has approved. So what Windows refuses to him is refused here as well.
///
/// All lists are read anew with every call. Nothing is taken from a message of a client except the
/// identifiers.
pub(crate) trait Probe: Send + Sync + 'static {
    /// All processes, with the number of the one that started each of them.
    fn processes(&self) -> Result<Vec<Listed>, Refusal>;

    /// Checks a process and opens it. The answer is a handle and not "yes", because a moment later
    /// the number can belong to another process.
    ///
    /// In this order, and whatever cannot be found out is [`Refusal::CheckFailed`]:
    ///
    /// 1. The numbers 0 and 4 are [`Refusal::CoreWindows`].
    /// 2. A number in `own` is [`Refusal::SelfTarget`]: the service and its client.
    /// 3. The process is opened only to look at it, with `PROCESS_QUERY_LIMITED_INFORMATION` and
    ///    `SYNCHRONIZE`. No process with this number is [`Refusal::Gone`].
    /// 4. Another start time is [`Refusal::IdentityChanged`]. So is another number: Windows ignores
    ///    the last two bits when it opens a process.
    /// 5. A process whose end stops Windows is [`Refusal::Critical`].
    /// 6. A process with any protection level is [`Refusal::Protected`].
    /// 7. The central programs of Windows are [`Refusal::CoreWindows`]. They count by their full
    ///    path in the system folder and by their session, and those without a file by the name that
    ///    the kernel gives them.
    /// 8. Security software is [`Refusal::SecuritySoftware`]: the services that protect Windows and
    ///    their processes, services with a launch protection, and the products that the Security
    ///    Center knows. If the Security Center does not answer in time, the first two count alone.
    /// 9. The process is opened once more with the rights for the change, and nothing beyond them.
    ///    What Windows does not allow is [`Refusal::NotAllowedByAcl`].
    /// 10. The start time is compared again. The result is this second handle, and the action uses
    ///     nothing else.
    fn pin(&self, id: ProcId, rights: Rights, own: &[u32]) -> Result<Process, Refusal>;

    /// Directly before the change, on the handle of [`Probe::pin`]: start time, critical and
    /// protection level are what they were.
    fn check_again(&self, process: &Process, id: ProcId) -> Result<(), Refusal>;

    /// The function of Windows has no documentation, so it is looked up while the service runs. If
    /// it is missing: [`Failure::Unsupported`].
    fn suspend(&self, process: &Process) -> Result<(), Failure>;

    /// As [`Probe::suspend`].
    fn resume(&self, process: &Process) -> Result<(), Failure>;

    /// Whether [`Probe::suspend`] and [`Probe::resume`] exist.
    fn can_suspend(&self) -> bool;

    /// All services, also those that do not run.
    fn services(&self) -> Result<Vec<Service>, Refusal>;

    /// Our own service is [`Refusal::SelfTarget`], the event log is [`Refusal::CoreWindows`], and
    /// security software is the same as for processes.
    fn check_service(&self, service: &Service) -> Result<(), Refusal>;

    /// The programs that start for every user and that Windows lets the user switch off.
    fn startup_entries(&self, source: StartupSource) -> Result<Vec<StartupEntry>, Refusal>;

    /// Which counters there are at all.
    fn available(&self) -> Streams;

    /// Counts these and nothing else from now on. What does not change goes on counting.
    fn measure(&self, streams: Streams);

    /// The counters of all processes. Called by one thread only, the one that also calls
    /// [`Probe::measure`].
    fn read(&self) -> Reading;
}

/// The counters at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) at: Mono,
    /// Bytes since the counting of this stream began. If it had to begin anew, the numbers go back,
    /// and everybody sees that. `None`: not counted, or not known. If the processes could not be
    /// read, there are none.
    pub(crate) processes: Vec<ExtraProc>,
    /// The events behind the network counters since the last reading.
    pub(crate) events: u64,
    /// Those that Windows could not deliver.
    pub(crate) lost_events: u32,
}

/// Stands here until the crate is connected. It finds nothing out, so everything is refused, and
/// there are no counters.
#[derive(Debug)]
pub(crate) struct NotConnected;

impl Probe for NotConnected {
    fn processes(&self) -> Result<Vec<Listed>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn pin(&self, _: ProcId, _: Rights, _: &[u32]) -> Result<Process, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn check_again(&self, _: &Process, _: ProcId) -> Result<(), Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn suspend(&self, _: &Process) -> Result<(), Failure> {
        Err(Failure::Refused(Refusal::CheckFailed))
    }

    fn resume(&self, _: &Process) -> Result<(), Failure> {
        Err(Failure::Refused(Refusal::CheckFailed))
    }

    fn can_suspend(&self) -> bool {
        true
    }

    fn services(&self) -> Result<Vec<Service>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn check_service(&self, _: &Service) -> Result<(), Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn startup_entries(&self, _: StartupSource) -> Result<Vec<StartupEntry>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn available(&self) -> Streams {
        Streams::empty()
    }

    fn measure(&self, _: Streams) {}

    fn read(&self) -> Reading {
        Reading {
            at: Mono(0),
            processes: Vec::new(),
            events: 0,
            lost_events: 0,
        }
    }
}
