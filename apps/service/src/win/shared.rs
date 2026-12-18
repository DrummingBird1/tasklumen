//! The lists and checks of the crate that the window reads with as well: what may be touched is
//! decided in one place for both.
//!
//! Only the part of `tasklumen-probe` without its engine is in the service. The counters of each
//! process are not connected yet, so none are offered.

use crate::os::{Failure, Listed, Name, Service, StartupEntry};
use crate::probe::{Probe, Reading, Rights};
use std::ffi::OsString;
use std::os::windows::io::AsHandle;
use tasklumen_ipc::ids::{EntryId, ProcId};
use tasklumen_ipc::msg::{Refusal, StartupSource, Streams};
use tasklumen_ipc::names::service::NAME;
use tasklumen_ipc::win::clock;
use tasklumen_ipc::win::process::Process;
use tasklumen_probe::guard::{self, OwnIds};
use tasklumen_probe::service::{self as shared, Startup};

/// Reads everything anew with every call. Nothing is kept between two requests.
#[derive(Debug, Default)]
pub(super) struct Shared;

impl Probe for Shared {
    fn processes(&self) -> Result<Vec<Listed>, Refusal> {
        let listed = shared::processes().map_err(refusal)?;
        let listed = listed.into_iter().map(|process| Listed {
            id: process.id,
            parent: process.parent,
            name: Name::new(&process.name),
        });
        Ok(listed.collect())
    }

    fn pin(&self, id: ProcId, rights: Rights, own: &[u32]) -> Result<Process, Refusal> {
        let me = own
            .iter()
            .fold(OwnIds::current(), |ids, pid| ids.with(*pid));
        let rights = match rights {
            Rights::Terminate => guard::Rights::Terminate,
            Rights::SuspendResume => guard::Rights::SuspendResume,
            Rights::SetInformation => guard::Rights::SetInformation,
        };
        let pinned = guard::pin(id, rights, &me, &shared::security()).map_err(refusal)?;
        Ok(Process::from_handle(pinned.into_handle()))
    }

    fn check_again(&self, process: &Process, id: ProcId) -> Result<(), Refusal> {
        guard::check_handle(process.as_handle(), id).map_err(refusal)
    }

    fn suspend(&self, process: &Process) -> Result<(), Failure> {
        shared::suspend(process.as_handle()).map_err(|why| Failure::Refused(refusal(why)))
    }

    fn resume(&self, process: &Process) -> Result<(), Failure> {
        shared::resume(process.as_handle()).map_err(|why| Failure::Refused(refusal(why)))
    }

    fn can_suspend(&self) -> bool {
        shared::can_suspend()
    }

    fn services(&self) -> Result<Vec<Service>, Refusal> {
        let service = |service: shared::Service| {
            Ok(Service {
                id: EntryId::of_service(&service.name).map_err(|_| Refusal::CheckFailed)?,
                shown_as: Name::new(&service.shown_as),
                process: service.pid,
                name: OsString::from(service.name),
            })
        };
        let all = shared::services().map_err(refusal)?;
        all.into_iter().map(service).collect()
    }

    fn check_service(&self, service: &Service) -> Result<(), Refusal> {
        let name = service.name.to_str().ok_or(Refusal::CheckFailed)?;
        let security = shared::security();
        shared::check_service(name, service.process, NAME, &security).map_err(refusal)
    }

    fn startup_entries(&self, source: StartupSource) -> Result<Vec<StartupEntry>, Refusal> {
        let place = match source {
            StartupSource::Run64 => Startup::Run64,
            StartupSource::Run32 => Startup::Run32,
            StartupSource::CommonFolder => Startup::CommonFolder,
        };
        let entry = |name: String| {
            Ok(StartupEntry {
                id: EntryId::of_startup(source, &name).map_err(|_| Refusal::CheckFailed)?,
                name: OsString::from(name),
            })
        };
        let names = shared::startup_names(place).map_err(refusal)?;
        names.into_iter().map(entry).collect()
    }

    fn available(&self) -> Streams {
        Streams::empty()
    }

    fn measure(&self, _: Streams) {}

    fn read(&self) -> Reading {
        Reading {
            at: clock::now(),
            processes: Vec::new(),
            events: 0,
            lost_events: 0,
        }
    }
}

/// The same reasons, as the pipe names them.
fn refusal(why: tasklumen_core::model::Refusal) -> Refusal {
    use tasklumen_core::model::Refusal as Why;
    match why {
        Why::Critical => Refusal::Critical,
        Why::Protected => Refusal::Protected,
        Why::CoreWindows => Refusal::CoreWindows,
        Why::SecuritySoftware => Refusal::SecuritySoftware,
        Why::SelfTarget => Refusal::SelfTarget,
        Why::HostsServices => Refusal::HostsServices,
        Why::TooMany => Refusal::TooMany,
        Why::Gone => Refusal::Gone,
        Why::IdentityChanged => Refusal::IdentityChanged,
        Why::NotAllowedByAcl => Refusal::NotAllowedByAcl,
        Why::CheckFailed => Refusal::CheckFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_program_of_the_user_is_checked_paused_and_ended() {
        let folder = std::env::var("SystemRoot").unwrap();
        let mut child = Command::new(format!(r"{folder}\System32\more.com"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let probe = Shared;
        let listed = probe.processes().unwrap();
        let id = listed
            .iter()
            .find(|process| process.id.pid == child.id())
            .map(|process| process.id)
            .unwrap();
        let pinned = probe.pin(id, Rights::SuspendResume, &[]).unwrap();
        assert_eq!(probe.check_again(&pinned, id), Ok(()));
        assert!(probe.can_suspend());
        assert_eq!(probe.suspend(&pinned), Ok(()));
        assert_eq!(probe.resume(&pinned), Ok(()));
        let own = [child.id()];
        assert_eq!(
            probe.pin(id, Rights::Terminate, &own).err(),
            Some(Refusal::SelfTarget)
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn services_and_startup_entries_have_their_ids() {
        let probe = Shared;
        let services = probe.services().unwrap();
        let log = services.iter().find(|service| service.name == "EventLog");
        let log = log.unwrap();
        assert_eq!(log.id, EntryId::of_service("EventLog").unwrap());
        assert_eq!(probe.check_service(log), Err(Refusal::CoreWindows));
        for source in [
            StartupSource::Run64,
            StartupSource::Run32,
            StartupSource::CommonFolder,
        ] {
            probe.startup_entries(source).unwrap();
        }
    }
}
