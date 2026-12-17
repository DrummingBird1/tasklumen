//! What the service manager of Windows knows about a service, and how to start one.

use super::{ClientError, Deadline, PAUSE};
use crate::win::error::{Context, Result, WinError};
use crate::win::handle::ScHandle;
use crate::win::wide::Wide;
use std::thread;
use windows::Win32::Foundation::{
    ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE,
    ERROR_SERVICE_REQUEST_TIMEOUT,
};
use windows::Win32::System::Services::{
    OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS_PROCESS, SERVICE_STOPPED,
    StartServiceW,
};
use windows::core::PCWSTR;

#[derive(Debug)]
pub(super) struct Service(ScHandle);

impl Service {
    /// `None`: it is not installed.
    pub(super) fn to_start(name: &str) -> Result<Option<Self>> {
        Self::open(name, SERVICE_QUERY_STATUS | SERVICE_START)
    }

    pub(super) fn open(name: &str, rights: u32) -> Result<Option<Self>> {
        let name = Wide::new(name)?;
        // SAFETY: both empty names are allowed. They stand for this PC and for what is in use.
        let manager = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) };
        let manager = manager.context("open the service manager")?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let manager = unsafe { ScHandle::own(manager) };
        // SAFETY: the manager is open, and the name ends with a 0.
        let service = unsafe { OpenServiceW(manager.raw(), name.pcwstr(), rights) };
        match service.context("open the service") {
            // SAFETY: the call succeeded, so this is a new handle that only we have.
            Ok(service) => Ok(Some(Self(unsafe { ScHandle::own(service) }))),
            Err(error) if error.is(ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn status(&self) -> Result<SERVICE_STATUS_PROCESS> {
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0;
        // SAFETY: the structure consists of numbers, so each of its bytes can be written, and it
        // outlives the slice.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                (&raw mut status).cast::<u8>(),
                size_of::<SERVICE_STATUS_PROCESS>(),
            )
        };
        // SAFETY: the service is open, and what Windows writes for this class is the structure.
        unsafe {
            QueryServiceStatusEx(
                self.0.raw(),
                SC_STATUS_PROCESS_INFO,
                Some(bytes),
                &raw mut needed,
            )
        }
        .context("read the state of the service")?;
        Ok(status)
    }

    /// `None`: it does not run, or not yet.
    pub(super) fn process(&self) -> Result<Option<u32>> {
        let status = self.status()?;
        Ok((status.dwCurrentState == SERVICE_RUNNING).then_some(status.dwProcessId))
    }

    /// Starts it if needed, and returns its process as soon as it runs.
    pub(super) fn run(&self, until: Deadline) -> std::result::Result<u32, ClientError> {
        let what = "start the service";
        let mut started = false;
        loop {
            let status = self.status()?;
            match status.dwCurrentState {
                SERVICE_RUNNING => return Ok(status.dwProcessId),
                SERVICE_STOPPED if started => {
                    let code = match status.dwWin32ExitCode {
                        0 => ERROR_SERVICE_NOT_ACTIVE.0,
                        code => code,
                    };
                    return Err(ClientError::NotStarted(WinError { what, code }));
                }
                SERVICE_STOPPED => {
                    self.start(what).map_err(ClientError::NotStarted)?;
                    started = true;
                }
                // It is on the way up, or on the way down and can be started then.
                _ => {}
            }
            if until.is_over() {
                let error = WinError::new(what, ERROR_SERVICE_REQUEST_TIMEOUT);
                return Err(ClientError::NotStarted(error));
            }
            thread::sleep(PAUSE);
        }
    }

    fn start(&self, what: &'static str) -> Result<()> {
        // SAFETY: the service is open, and it gets no arguments.
        match unsafe { StartServiceW(self.0.raw(), None) }.context(what) {
            Err(error) if error.is(ERROR_SERVICE_ALREADY_RUNNING) => Ok(()),
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::process::Process;
    use std::time::Duration;

    /// It runs on every PC, and everybody may ask about it.
    const RUNNING: &str = "EventLog";

    #[test]
    fn a_service_that_runs_names_its_process() {
        let service = Service::open(RUNNING, SERVICE_QUERY_STATUS)
            .unwrap()
            .unwrap();
        let process = service.process().unwrap().unwrap();
        assert_eq!(service.run(Deadline::after(Duration::ZERO)), Ok(process));
        // The services are in a session of their own, and their processes are ours to look at only
        // with more rights.
        assert_ne!(process, std::process::id());
        if let Ok(process) = Process::open(process, Default::default()) {
            assert_eq!(process.session(), Ok(0));
        }
    }

    #[test]
    fn a_service_that_does_not_exist_is_no_error() {
        let missing = Service::to_start("TasklumenTest-missing").unwrap();
        assert!(missing.is_none());
    }
}
