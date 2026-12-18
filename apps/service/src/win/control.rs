//! How Windows starts and stops the service.

use super::log::Log;
use super::server::{Server, failed};
use super::shared::Shared;
use super::system::System;
use super::threads::Threads;
use crate::audit::Record;
use crate::hub::Hub;
use crate::os::SessionChange;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::names::{self, event, registry, service};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Context, Result as WinResult, WinError};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::registry::{Hive, Lasting, Registry, Value};
use tasklumen_ipc::win::server::Listener;
use tasklumen_ipc::win::wide::Wide;
use tasklumen_ipc::win::{random, sd};
use windows::Win32::Foundation::{
    ERROR_ALREADY_INITIALIZED, ERROR_CALL_NOT_IMPLEMENTED, ERROR_INVALID_DATA, NO_ERROR,
};
use windows::Win32::System::RemoteDesktop::WTSSESSION_NOTIFICATION;
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_SHUTDOWN,
    SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOP_PENDING,
    SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
    StartServiceCtrlDispatcherW,
};
use windows::core::PWSTR;

/// How long an action that has begun may take to come to an end. Stopping one service takes up to
/// 30 seconds, and starting it again too.
const PATIENCE: Duration = Duration::from_secs(120);
/// The same when the PC goes down. Windows gives all services together a few seconds.
const LITTLE_PATIENCE: Duration = Duration::from_secs(3);
/// How long the last entries for the event log may take.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// How long Windows waits for another sign of life, in milliseconds.
const NEXT_SIGN: u32 = 10_000;

/// What the functions have in common that Windows calls.
struct Control {
    stop: Event,
    /// The PC goes down.
    is_shutdown: AtomicBool,
    /// As soon as there is one.
    hub: OnceLock<Arc<Hub<System<Shared>>>>,
    /// The protection that this Windows does not have.
    missing: Vec<WinError>,
}

static CONTROL: OnceLock<Control> = OnceLock::new();

/// Returns when the service has stopped. An error: Windows has not started this program as a
/// service.
pub(super) fn run(missing: Vec<WinError>) -> WinResult<()> {
    let what = "run as a service";
    let control = Control {
        stop: Event::unnamed()?,
        is_shutdown: AtomicBool::new(false),
        hub: OnceLock::new(),
        missing,
    };
    let is_second = CONTROL.set(control).is_err();
    if is_second {
        return Err(WinError::new(what, ERROR_ALREADY_INITIALIZED));
    }
    let mut name = Wide::new(service::NAME)?;
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.pwstr(),
            lpServiceProc: Some(main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry. It and the name in it outlive the call, which
    // returns only when the service has stopped.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.context(what)
}

/// Windows calls it on a thread of its own.
extern "system" fn main(_: u32, _: *mut PWSTR) {
    let (Some(control), Ok(handle)) = (CONTROL.get(), register()) else {
        // We cannot tell Windows anything, not even that we stop. So it must see that the program
        // ends. Otherwise it would wait for us for ever.
        std::process::exit(1);
    };
    let status = Status {
        handle,
        signs: AtomicU32::new(0),
    };
    status.report(SERVICE_START_PENDING, 0);

    let log = Arc::new(Log::default());
    let writer: Arc<Threads> = Arc::default();
    let write = {
        let log = log.clone();
        move || log.run()
    };
    // The service also works without a log.
    let _ = writer.start("event log", write);
    let code = match serve(control, &status, &log) {
        Ok(()) => NO_ERROR.0,
        Err(error) => {
            log.push(failed(error));
            error.code
        }
    };
    status.report(SERVICE_STOP_PENDING, 0);
    log.finish();
    writer.wait(LAST_WORDS);
    // After this, Windows may end the program at any moment.
    status.report(SERVICE_STOPPED, code);
}

fn register() -> WinResult<SERVICE_STATUS_HANDLE> {
    let name = Wide::new(service::NAME)?;
    // SAFETY: the name ends with a 0. `on_control` needs no context, and can be called as long as
    // the program runs.
    let handle = unsafe { RegisterServiceCtrlHandlerExW(name.pcwstr(), Some(on_control), None) };
    handle.context("get in touch with the service control manager")
}

fn serve(control: &Control, status: &Status, log: &Arc<Log>) -> WinResult<()> {
    for missing in &control.missing {
        log.push(Record::new(event::Event::Degraded).with("not available", missing));
    }
    let install = Install::of_this_pc()?;
    let name = names::pipe::service(random::nonce()?);
    let listener = Listener::new(&name, sd::PIPE_SDDL)?;
    let mut server = Server::start(
        listener,
        install,
        own_version()?,
        Shared::default(),
        log.clone(),
    )?;
    let _ = control.hub.set(server.hub().clone());

    let machine = Hive::machine();
    // Clients look for the name only after they have seen that the service runs.
    let result = publish(&machine, &name).and_then(|()| {
        status.report(SERVICE_RUNNING, 0);
        server.serve(&control.stop)
    });
    status.report(SERVICE_STOP_PENDING, 0);
    // Nobody looks for us any more. If it stays, clients notice that there is no such pipe.
    let _ = machine.delete(registry::SERVICE, registry::PIPE_NAME);
    let patience = if control.is_shutdown.load(Ordering::SeqCst) {
        LITTLE_PATIENCE
    } else {
        PATIENCE
    };
    server.stop(patience, || status.report(SERVICE_STOP_PENDING, 0));
    result
}

fn own_version() -> WinResult<BStr<32>> {
    let wrong = WinError::new("read our own version", ERROR_INVALID_DATA);
    let version = AppVersion::this().map_err(|_| wrong)?;
    BStr::new(version.as_str()).map_err(|_| wrong)
}

/// Tells clients the name of the pipe. The key goes when Windows restarts, so no name is left
/// after a crash of the PC.
fn publish(machine: &impl Registry, name: &str) -> WinResult<()> {
    machine.create_key(registry::SERVICE, Lasting::UntilRestart)?;
    machine.write(
        registry::SERVICE,
        registry::PIPE_NAME,
        &Value::from_text(name),
    )
}

/// What Windows knows about us.
struct Status {
    handle: SERVICE_STATUS_HANDLE,
    /// Counts up as long as something is going on.
    signs: AtomicU32,
}

impl Status {
    fn report(&self, state: SERVICE_STATUS_CURRENT_STATE, code: u32) {
        let is_moving = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
            } else {
                0
            },
            dwWin32ExitCode: code,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: if is_moving {
                self.signs.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
            } else {
                0
            },
            dwWaitHint: if is_moving { NEXT_SIGN } else { 0 },
        };
        // If Windows does not take it, nobody else could be told either.
        // SAFETY: the handle comes from Windows and is never closed, and the structure outlives
        // the call.
        let _ = unsafe { SetServiceStatus(self.handle, &raw const status) };
    }
}

/// Windows calls it on the thread of the dispatcher, and waits for it.
///
/// # Safety
///
/// `data` is what Windows gives together with `control`.
unsafe extern "system" fn on_control(
    control: u32,
    kind: u32,
    data: *mut c_void,
    _: *mut c_void,
) -> u32 {
    let Some(shared) = CONTROL.get() else {
        return ERROR_CALL_NOT_IMPLEMENTED.0;
    };
    match control {
        SERVICE_CONTROL_INTERROGATE => {}
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            if control == SERVICE_CONTROL_SHUTDOWN {
                shared.is_shutdown.store(true, Ordering::SeqCst);
            }
            if let Err(error) = shared.stop.set() {
                return error.code;
            }
        }
        SERVICE_CONTROL_SESSIONCHANGE => {
            // SAFETY: with this control, `data` is this structure, or null if there is none.
            let session = unsafe { data.cast::<WTSSESSION_NOTIFICATION>().as_ref() };
            if let (Some(hub), Some(session), Some(change)) =
                (shared.hub.get(), session, session_change(kind))
            {
                hub.session_changed(session.dwSessionId, change);
            }
        }
        _ => return ERROR_CALL_NOT_IMPLEMENTED.0,
    }
    NO_ERROR.0
}

/// The numbers belong to the messages of windows, and the service uses nothing else from there.
fn session_change(kind: u32) -> Option<SessionChange> {
    Some(match kind {
        // WTS_CONSOLE_CONNECT and WTS_REMOTE_CONNECT.
        1 | 3 => SessionChange::Connected,
        // WTS_CONSOLE_DISCONNECT and WTS_REMOTE_DISCONNECT.
        2 | 4 => SessionChange::Disconnected,
        // WTS_SESSION_LOGOFF and WTS_SESSION_TERMINATE.
        6 | 11 => SessionChange::SignedOut,
        // WTS_SESSION_LOCK.
        7 => SessionChange::Locked,
        // WTS_SESSION_UNLOCK.
        8 => SessionChange::Unlocked,
        // Somebody signs in, or something about the session that we do not use.
        _ => return None,
    })
}
