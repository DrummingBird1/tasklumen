//! Starting and stopping services.

use super::failure;
use crate::os::Failure;
use std::ffi::{OsStr, OsString};
use std::time::{Duration, Instant};
use tasklumen_ipc::msg::Refusal;
use tasklumen_ipc::win::error::{Context, Result as WinResult, WinError};
use tasklumen_ipc::win::handle::ScHandle;
use tasklumen_ipc::win::wide::{Wide, from_pwstr};
use windows::Win32::Foundation::{
    ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_CANNOT_ACCEPT_CTRL,
    ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_REQUEST_TIMEOUT,
};
use windows::Win32::System::Services::{
    ControlService, ENUM_SERVICE_STATUSW, EnumDependentServicesW, OpenSCManagerW, OpenServiceW,
    QueryServiceStatusEx, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_ACTIVE,
    SERVICE_CONTROL_STOP, SERVICE_ENUMERATE_DEPENDENTS, SERVICE_PAUSED, SERVICE_QUERY_STATUS,
    SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
    SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED, StartServiceW,
};
use windows::core::PCWSTR;

/// How long one service has time to stop or to start.
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(100);
/// How much room the list of services gets that need another one, in units of 8 bytes. Windows
/// refuses more than the last size.
const ROOM: [usize; 3] = [512, 8 * 1024, 32 * 1024];

fn open(name: &OsStr, rights: u32) -> WinResult<ScHandle> {
    let what = "open a service";
    // SAFETY: null stands for this PC and for its list of services.
    let manager = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) };
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let manager = unsafe { ScHandle::own(manager.context(what)?) };
    let name = Wide::new(name)?;
    // SAFETY: the manager is open during the call, and the name ends with a 0.
    let service = unsafe { OpenServiceW(manager.raw(), name.pcwstr(), rights) };
    // SAFETY: the call succeeded, so this is a new handle that only we have. It does not need the
    // manager any more.
    Ok(unsafe { ScHandle::own(service.context(what)?) })
}

fn service_failure(error: WinError) -> Failure {
    if error.is(ERROR_SERVICE_DOES_NOT_EXIST) {
        Failure::Refused(Refusal::Gone)
    } else if error.is(ERROR_SERVICE_REQUEST_TIMEOUT) {
        Failure::TimedOut
    } else {
        failure(error)
    }
}

fn status(service: &ScHandle) -> WinResult<SERVICE_STATUS_PROCESS> {
    let mut answer = [0_u32; size_of::<SERVICE_STATUS_PROCESS>() / 4];
    let mut needed = 0;
    // SAFETY: the numbers have no padding, so they can be written as bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(answer.as_mut_ptr().cast(), size_of_val(&answer)) };
    // SAFETY: the service is open, and the result outlives the call.
    unsafe {
        QueryServiceStatusEx(
            service.raw(),
            SC_STATUS_PROCESS_INFO,
            Some(bytes),
            &raw mut needed,
        )
    }
    .context("read the state of a service")?;
    // SAFETY: Windows has filled the structure. It consists of numbers of 32 bits, so every
    // content is valid, and `answer` is aligned for it.
    Ok(unsafe { answer.as_ptr().cast::<SERVICE_STATUS_PROCESS>().read() })
}

/// The names of the services that run and need this one. Windows gives them in the order in which
/// they have to stop.
pub(super) fn running_dependents(name: &OsStr) -> Result<Vec<OsString>, Failure> {
    let service = open(name, SERVICE_ENUMERATE_DEPENDENTS).map_err(service_failure)?;
    for room in ROOM {
        match dependents_in(&service, room) {
            Err(error) if error.is(ERROR_MORE_DATA) => {}
            result => return result.map_err(failure),
        }
    }
    Err(Failure::Win32(ERROR_MORE_DATA.0))
}

fn dependents_in(service: &ScHandle, room: usize) -> WinResult<Vec<OsString>> {
    // The structure begins with a pointer, so the place for it must be aligned for that.
    let mut answer = vec![0_u64; room];
    let size = size_of_val(answer.as_slice());
    let (mut needed, mut count) = (0, 0);
    // SAFETY: the service is open, Windows may write as many bytes as `answer` has, and the two
    // results outlive the call.
    unsafe {
        EnumDependentServicesW(
            service.raw(),
            SERVICE_ACTIVE,
            Some(answer.as_mut_ptr().cast()),
            u32::try_from(size).unwrap_or(0),
            &raw mut needed,
            &raw mut count,
        )
    }
    .context("read what needs a service")?;
    let first = answer.as_ptr().cast::<ENUM_SERVICE_STATUSW>();
    // SAFETY: Windows has written this many structures to the beginning of `answer`.
    let found = unsafe { std::slice::from_raw_parts(first, count as usize) };
    // SAFETY: each name lies in `answer` too, and ends with a 0.
    let names = found
        .iter()
        .map(|one| unsafe { from_pwstr(one.lpServiceName) });
    Ok(names.collect())
}

/// Returns when it has stopped. One that does not run is gone.
pub(super) fn stop(name: &OsStr) -> Result<(), Failure> {
    let began = Instant::now();
    let service = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS).map_err(service_failure)?;
    let mut answer = SERVICE_STATUS::default();
    // SAFETY: the service is open, and the result outlives the call.
    let result = unsafe { ControlService(service.raw(), SERVICE_CONTROL_STOP, &raw mut answer) };
    match result.context("stop a service") {
        Ok(()) => {}
        Err(error) if error.is(ERROR_SERVICE_NOT_ACTIVE) => {
            return Err(Failure::Refused(Refusal::Gone));
        }
        // Perhaps somebody else has told it to stop a moment ago.
        Err(error) if error.is(ERROR_SERVICE_CANNOT_ACCEPT_CTRL) => {
            let now = status(&service).map_err(failure)?.dwCurrentState;
            if now != SERVICE_STOP_PENDING && now != SERVICE_STOPPED {
                return Err(failure(error));
            }
        }
        Err(error) => return Err(service_failure(error)),
    }
    wait_for(&service, SERVICE_STOPPED, began)
}

/// Returns when it runs, also if it did before.
pub(super) fn start(name: &OsStr) -> Result<(), Failure> {
    let began = Instant::now();
    let service = open(name, SERVICE_START | SERVICE_QUERY_STATUS).map_err(service_failure)?;
    // SAFETY: the service is open, and it gets no arguments.
    let result = unsafe { StartServiceW(service.raw(), None) };
    match result.context("start a service") {
        Ok(()) => {}
        Err(error) if error.is(ERROR_SERVICE_ALREADY_RUNNING) => {}
        Err(error) => return Err(service_failure(error)),
    }
    wait_for(&service, SERVICE_RUNNING, began)
}

fn wait_for(
    service: &ScHandle,
    wanted: SERVICE_STATUS_CURRENT_STATE,
    began: Instant,
) -> Result<(), Failure> {
    loop {
        let status = status(service).map_err(failure)?;
        match status.dwCurrentState {
            now if now == wanted => return Ok(()),
            // It was to start and has ended. One that has done its work reports no error.
            SERVICE_STOPPED => {
                return match status.dwWin32ExitCode {
                    0 => Ok(()),
                    code => Err(Failure::Win32(code)),
                };
            }
            // It runs already, and only its own program can tell it to go on.
            SERVICE_PAUSED if wanted == SERVICE_RUNNING => {
                return Err(Failure::Win32(ERROR_SERVICE_ALREADY_RUNNING.0));
            }
            _ => {}
        }
        if began.elapsed() >= PATIENCE {
            return Err(Failure::TimedOut);
        }
        std::thread::sleep(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::testing;

    const GONE: Failure = Failure::Refused(Refusal::Gone);

    #[test]
    fn the_services_that_need_another_one_are_found() {
        // Everybody may ask for those of this service, and nearly everything in the network needs
        // it.
        let names = running_dependents("nsi".as_ref()).unwrap();
        let is_there = |name: &OsString| name.eq_ignore_ascii_case("LanmanWorkstation");
        assert!(names.iter().any(is_there), "{names:?}");
        assert!(names.len() > 2, "{names:?}");
        assert_eq!(running_dependents("TasklumenNobody".as_ref()), Err(GONE));

        let service = open("nsi".as_ref(), SERVICE_ENUMERATE_DEPENDENTS).unwrap();
        let little = dependents_in(&service, 8).unwrap_err();
        assert!(little.is(ERROR_MORE_DATA), "{little}");
        // On a PC where the first size is not enough, the others must not be too much.
        for room in &ROOM[1..] {
            assert!(dependents_in(&service, *room).is_ok());
        }
    }

    #[test]
    fn a_service_that_does_not_exist_is_gone() {
        let name = "TasklumenNobody".as_ref();
        assert_eq!(stop(name), Err(GONE));
        assert_eq!(start(name), Err(GONE));
    }

    #[test]
    fn starting_what_runs_changes_nothing_and_needs_the_right() {
        // This one always runs. A normal user may not start services like it.
        let result = start("RpcSs".as_ref());
        let refused = Failure::Refused(Refusal::NotAllowedByAcl);
        assert!(result == Ok(()) || result == Err(refused), "{result:?}");
    }

    #[test]
    #[ignore = "changes the PC"]
    fn a_service_stops_and_starts_again() {
        testing::only_on_a_disposable_machine();
        let name = "W32Time".as_ref();
        assert_eq!(start(name), Ok(()));
        assert_eq!(start(name), Ok(()));
        assert_eq!(stop(name), Ok(()));
        assert_eq!(stop(name), Err(GONE));
        assert_eq!(start(name), Ok(()));
    }
}
