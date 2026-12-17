//! Our service, as the service manager of Windows knows it.

use crate::problem::Problem;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::msg::Role;
use tasklumen_ipc::names::service::{NAME, PRIVILEGES};
use tasklumen_ipc::names::{exit, file};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::client::Client;
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::handle::{LocalMem, ScHandle};
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::registry::{Hive, Registry};
use tasklumen_ipc::win::sd::{LocalSd, SERVICE_SDDL};
use tasklumen_ipc::win::wide::{Wide, from_pwstr};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER,
    ERROR_SERVICE_CANNOT_ACCEPT_CTRL, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_REQUEST_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::Storage::FileSystem::DELETE;
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, ControlService, CreateServiceW, DeleteService,
    ENUM_SERVICE_TYPE, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfig2W,
    QueryServiceConfigW, QueryServiceObjectSecurity, QueryServiceStatusEx, SC_ACTION,
    SC_ACTION_NONE, SC_ACTION_RESTART, SC_ACTION_TYPE, SC_MANAGER_CONNECT,
    SC_MANAGER_CREATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_ALL_ACCESS, SERVICE_CONFIG,
    SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
    SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
    SERVICE_CONFIG_SERVICE_SID_INFO, SERVICE_CONTROL_STOP, SERVICE_DEMAND_START,
    SERVICE_DESCRIPTIONW, SERVICE_ERROR, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONS_FLAG,
    SERVICE_FAILURE_ACTIONSW, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS,
    SERVICE_REQUIRED_PRIVILEGES_INFOW, SERVICE_SID_INFO, SERVICE_SID_TYPE_UNRESTRICTED,
    SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOP_PENDING,
    SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS, SetServiceObjectSecurity,
};
use windows::Win32::System::Threading::PROCESS_TERMINATE;
use windows::core::{BOOL, PCWSTR, PWSTR};

/// In the list of services.
const DISPLAY_NAME: &str = "Tasklumen service";
const DESCRIPTION: &str = "Reads for Tasklumen what only Windows itself may see, and ends or \
                           changes programs after an administrator has approved it. It runs only \
                           while Tasklumen needs it.";
const ACCOUNT: &str = "LocalSystem";

/// After its first crash Windows starts it again, after so many milliseconds. After the next one
/// it stays away until somebody needs it.
const ACTIONS: [(SC_ACTION_TYPE, u32); 2] = [(SC_ACTION_RESTART, 5_000), (SC_ACTION_NONE, 0)];
/// So many seconds without a crash make the next one the first again: a day.
const FORGET: u32 = 86_400;

/// The service manager and all services have their settings below this key.
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";

/// How long the service may take to end, or to say hello after several tries.
const TIME: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(50);

/// Everything that we set, as Windows returns it.
#[derive(Debug, PartialEq, Eq)]
struct Settings {
    kind: ENUM_SERVICE_TYPE,
    start: SERVICE_START_TYPE,
    on_error: SERVICE_ERROR,
    /// The program, always in quotes. Without them Windows would also try `C:\Program.exe`.
    line: OsString,
    group: OsString,
    needs: Vec<OsString>,
    account: OsString,
    display_name: OsString,
    description: OsString,
    /// Other programs can name the service in an access list.
    sid: u32,
    privileges: Vec<OsString>,
    forget: u32,
    actions: Vec<(SC_ACTION_TYPE, u32)>,
    also_without_crash: bool,
    /// Who may do what with it.
    access: String,
}

impl Settings {
    fn of(program: &Path) -> Result<Self> {
        let mut line = OsString::from("\"");
        line.push(program);
        line.push("\"");
        let access = LocalSd::new(SERVICE_SDDL)?;
        Ok(Self {
            kind: SERVICE_WIN32_OWN_PROCESS,
            start: SERVICE_DEMAND_START,
            on_error: SERVICE_ERROR_NORMAL,
            line,
            group: OsString::new(),
            needs: Vec::new(),
            account: ACCOUNT.into(),
            display_name: DISPLAY_NAME.into(),
            description: DESCRIPTION.into(),
            sid: SERVICE_SID_TYPE_UNRESTRICTED,
            privileges: PRIVILEGES.map(OsString::from).into(),
            forget: FORGET,
            actions: ACTIONS.into(),
            also_without_crash: false,
            // SAFETY: the descriptor lives during the call.
            access: unsafe { access_of(access.psd()) }?,
        })
    }

    /// All of them, whether the service is new or not. So nothing stays of what somebody else or
    /// another version has set.
    fn write(&self, service: &ScHandle) -> Result<()> {
        let line = Wide::new(&self.line)?;
        let group = Wide::new(&self.group)?;
        let needs = List::new(&self.needs)?;
        let account = Wide::new(&self.account)?;
        let no_password = Wide::new("")?;
        let display_name = Wide::new(&self.display_name)?;
        // SAFETY: the service is open with every right. All texts end with a 0, the list with two,
        // and they outlive the call.
        unsafe {
            ChangeServiceConfigW(
                service.raw(),
                self.kind,
                self.start,
                self.on_error,
                line.pcwstr(),
                group.pcwstr(),
                None,
                needs.pcwstr(),
                account.pcwstr(),
                no_password.pcwstr(),
                display_name.pcwstr(),
            )
        }
        .context("change the service")?;

        let mut description = Wide::new(&self.description)?;
        let mut description = SERVICE_DESCRIPTIONW {
            lpDescription: description.pwstr(),
        };
        let mut sid = SERVICE_SID_INFO {
            dwServiceSidType: self.sid,
        };
        let mut privileges = List::new(&self.privileges)?;
        let mut privileges = SERVICE_REQUIRED_PRIVILEGES_INFOW {
            pmszRequiredPrivileges: privileges.pwstr(),
        };
        let mut without_crash = SERVICE_FAILURE_ACTIONS_FLAG {
            fFailureActionsOnNonCrashFailures: BOOL::from(self.also_without_crash),
        };
        // SAFETY: each structure is the one for its level, and what they point to still lives.
        unsafe {
            change(service, SERVICE_CONFIG_DESCRIPTION, &mut description)?;
            change(service, SERVICE_CONFIG_SERVICE_SID_INFO, &mut sid)?;
            change(
                service,
                SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
                &mut privileges,
            )?;
            change(
                service,
                SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
                &mut without_crash,
            )?;
        }
        write_actions(service, self.forget, &self.actions)?;

        let access = LocalSd::new(SERVICE_SDDL)?;
        // SAFETY: the service is open with every right, and the descriptor outlives the call.
        unsafe { SetServiceObjectSecurity(service.raw(), DACL_SECURITY_INFORMATION, access.psd()) }
            .context("say who may use the service")
    }

    fn read(service: &ScHandle) -> Result<Self> {
        let main = Answer::of(
            "read the settings of the service",
            |memory, size, needed| {
                // SAFETY: the memory has this size, and the number outlives the call.
                unsafe { QueryServiceConfigW(service.raw(), Some(memory.cast()), size, needed) }
            },
        )?;
        let more = |level| {
            Answer::of(
                "read the settings of the service",
                |memory, size, needed| {
                    // SAFETY: the memory has this size, and nobody else uses it.
                    let bytes = unsafe { std::slice::from_raw_parts_mut(memory, size as usize) };
                    // SAFETY: the service is open, and the number outlives the call.
                    unsafe { QueryServiceConfig2W(service.raw(), level, Some(bytes), needed) }
                },
            )
        };
        let description = more(SERVICE_CONFIG_DESCRIPTION)?;
        let sid = more(SERVICE_CONFIG_SERVICE_SID_INFO)?;
        let privileges = more(SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO)?;
        let actions = more(SERVICE_CONFIG_FAILURE_ACTIONS)?;
        let without_crash = more(SERVICE_CONFIG_FAILURE_ACTIONS_FLAG)?;
        let access = Answer::of("read who may use the service", |memory, size, needed| {
            let parts = DACL_SECURITY_INFORMATION.0;
            let memory = PSECURITY_DESCRIPTOR(memory.cast());
            // SAFETY: the memory has this size, and the number outlives the call.
            unsafe { QueryServiceObjectSecurity(service.raw(), parts, Some(memory), size, needed) }
        })?;

        // SAFETY: Windows has filled each answer with the structure of its level. The texts that
        // they point to lie behind them in the same memory, and all end with a 0.
        unsafe {
            let main: &QUERY_SERVICE_CONFIGW = main.get();
            let actions: &SERVICE_FAILURE_ACTIONSW = actions.get();
            let description: &SERVICE_DESCRIPTIONW = description.get();
            let sid: &SERVICE_SID_INFO = sid.get();
            let privileges: &SERVICE_REQUIRED_PRIVILEGES_INFOW = privileges.get();
            let without_crash: &SERVICE_FAILURE_ACTIONS_FLAG = without_crash.get();
            Ok(Self {
                kind: main.dwServiceType,
                start: main.dwStartType,
                on_error: main.dwErrorControl,
                line: from_pwstr(main.lpBinaryPathName),
                group: from_pwstr(main.lpLoadOrderGroup),
                needs: texts(main.lpDependencies),
                account: from_pwstr(main.lpServiceStartName),
                display_name: from_pwstr(main.lpDisplayName),
                description: from_pwstr(description.lpDescription),
                sid: sid.dwServiceSidType,
                privileges: texts(privileges.pmszRequiredPrivileges),
                forget: actions.dwResetPeriod,
                actions: (0..actions.cActions as usize)
                    .map(|index| *actions.lpsaActions.add(index))
                    .map(|action| (action.Type, action.Delay))
                    .collect(),
                also_without_crash: without_crash.fFailureActionsOnNonCrashFailures.as_bool(),
                access: access_of(PSECURITY_DESCRIPTOR(access.0.as_ptr().cast_mut().cast()))?,
            })
        }
    }
}

/// Creates the service or changes it, and reads every setting back.
pub fn set_up(program: &Path) -> Result<()> {
    let wanted = Settings::of(program)?;
    let started = Instant::now();
    let found = loop {
        match open_or_create(&wanted).and_then(|service| {
            wanted.write(&service)?;
            Settings::read(&service)
        }) {
            // An earlier setup has deleted it, and it goes when the last program closes it. So we
            // must not have it open while we wait.
            Err(error) if error.is(ERROR_SERVICE_MARKED_FOR_DELETE) && started.elapsed() < TIME => {
                thread::sleep(PAUSE);
            }
            result => break result?,
        }
    };
    if found != wanted {
        return Err(WinError::new(
            "compare the settings of the service",
            ERROR_INVALID_DATA,
        ));
    }
    Hive::machine().flush(SERVICES)
}

/// `None`: there is no service. A path that is not written as we write it is returned as it is, so
/// it is equal to none of ours.
pub fn program() -> Result<Option<PathBuf>> {
    let Some(service) = open(SERVICE_QUERY_CONFIG)? else {
        return Ok(None);
    };
    let main = Answer::of("read the program of the service", |memory, size, needed| {
        // SAFETY: the memory has this size, and the number outlives the call.
        unsafe { QueryServiceConfigW(service.raw(), Some(memory.cast()), size, needed) }
    })?;
    // SAFETY: Windows has filled the answer with this structure, and its texts end with a 0.
    let line = unsafe { from_pwstr(main.get::<QUERY_SERVICE_CONFIGW>().lpBinaryPathName) };
    let path = line
        .to_str()
        .and_then(|line| line.strip_prefix('"')?.strip_suffix('"'));
    Ok(Some(
        path.map_or_else(|| PathBuf::from(&line), PathBuf::from),
    ))
}

/// Returns when its process has ended. One that does not end is ended by force: it writes no files,
/// and whoever installs a new version must not wait for ever for the old one.
pub fn stop(install: &Install) -> Result<()> {
    let Some(service) = open(SERVICE_ALL_ACCESS)? else {
        return Ok(());
    };
    let process = process_of(&service)?;
    let is_stopped = ask_to_stop(&service);
    let Some(process) = process else {
        return is_stopped.map(drop);
    };
    if process.wait(Some(if is_stopped == Ok(true) {
        TIME
    } else {
        Duration::ZERO
    }))? {
        return Ok(());
    }
    if install
        .version_of(&process.image()?, &[file::SERVICE])
        .is_none()
    {
        // Somebody has put another program in its place, and that one we do not know.
        is_stopped?;
        return Err(WinError::new(
            "stop the service",
            ERROR_SERVICE_REQUEST_TIMEOUT,
        ));
    }
    // This looks like a crash, and Windows would start it again.
    write_actions(&service, 0, &[])?;
    let ended = process.terminate(exit::FAILED_AND_UNDONE);
    let is_gone = process.wait(Some(TIME))?;
    // The service manager must have seen it before it may know again what to do after a crash.
    let is_stopped = wait_for_the_end(&service);
    write_actions(&service, FORGET, &ACTIONS)?;
    if is_gone {
        is_stopped.map(drop)
    } else {
        ended.and(Err(WinError::new(
            "end the service",
            ERROR_SERVICE_REQUEST_TIMEOUT,
        )))
    }
}

/// Returns when nothing can start it any more. If another program still has it open, such as the
/// window "Services", Windows removes the entry when that one closes it.
pub fn delete() -> Result<()> {
    if let Some(service) = open(DELETE.0)? {
        // SAFETY: the service is open with this right.
        match unsafe { DeleteService(service.raw()) }.context("delete the service") {
            Err(error) if error.is(ERROR_SERVICE_MARKED_FOR_DELETE) => {}
            result => result?,
        }
    }
    let started = Instant::now();
    while open(SERVICE_QUERY_STATUS)?.is_some() && started.elapsed() < TIME {
        thread::sleep(PAUSE);
    }
    Hive::machine().flush(SERVICES)
}

/// Starts the service and says hello. It must be the one of this version.
pub fn hello(version: &AppVersion) -> std::result::Result<(), Problem> {
    let started = Instant::now();
    let client = loop {
        match Client::connect(Role::Cli) {
            // On a slow PC a new program can need more than the time that an app would wait.
            Err(error) if started.elapsed() >= TIME => {
                return Err(Problem::Service(error.to_string()));
            }
            Err(_) => thread::sleep(PAUSE),
            Ok(client) => break client,
        }
    };
    let found = client.service_version();
    if found == version.as_str() {
        Ok(())
    } else {
        Err(Problem::Service(format!("it is version {found}")))
    }
}

fn manager(access: u32) -> Result<ScHandle> {
    // SAFETY: without names it is the manager of this PC.
    let manager = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) };
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    Ok(unsafe { ScHandle::own(manager.context("open the list of services")?) })
}

/// `None`: there is no service.
fn open(access: u32) -> Result<Option<ScHandle>> {
    open_named(NAME, access)
}

fn open_named(name: &str, access: u32) -> Result<Option<ScHandle>> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let name = Wide::new(name)?;
    // SAFETY: the manager is open, and the name ends with a 0.
    let service = unsafe { OpenServiceW(manager.raw(), name.pcwstr(), access) };
    match service.context("open the service") {
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        Ok(service) => Ok(Some(unsafe { ScHandle::own(service) })),
        Err(error) if error.is(ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
        Err(error) => Err(error),
    }
}

fn open_or_create(wanted: &Settings) -> Result<ScHandle> {
    if let Some(service) = open(SERVICE_ALL_ACCESS)? {
        return Ok(service);
    }
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let name = Wide::new(NAME)?;
    let line = Wide::new(&wanted.line)?;
    let nothing = PCWSTR::null();
    // SAFETY: the manager is open, and both texts end with a 0. Without an account it is that of
    // Windows itself.
    let service = unsafe {
        CreateServiceW(
            manager.raw(),
            name.pcwstr(),
            nothing,
            SERVICE_ALL_ACCESS,
            wanted.kind,
            wanted.start,
            wanted.on_error,
            line.pcwstr(),
            nothing,
            None,
            nothing,
            nothing,
            nothing,
        )
    };
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    Ok(unsafe { ScHandle::own(service.context("create the service")?) })
}

fn status(service: &ScHandle) -> Result<SERVICE_STATUS_PROCESS> {
    let what = "ask for the state of the service";
    let status = Answer::of(what, |memory, size, needed| {
        // SAFETY: the memory has this size, and nobody else uses it.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory, size as usize) };
        // SAFETY: the service is open, and the number outlives the call.
        unsafe { QueryServiceStatusEx(service.raw(), SC_STATUS_PROCESS_INFO, Some(bytes), needed) }
    })?;
    // SAFETY: Windows has filled the answer with this structure.
    Ok(*unsafe { status.get::<SERVICE_STATUS_PROCESS>() })
}

/// `None`: it does not run.
fn process_of(service: &ScHandle) -> Result<Option<Process>> {
    loop {
        let pid = status(service)?.dwProcessId;
        if pid == 0 {
            return Ok(None);
        }
        match Process::open(pid, PROCESS_TERMINATE) {
            Err(error) if error.is(ERROR_INVALID_PARAMETER) => {}
            Err(error) => return Err(error),
            // As long as Windows calls it the one of the service, the number has no new owner.
            Ok(process) if status(service)?.dwProcessId == pid => return Ok(Some(process)),
            Ok(_) => {}
        }
        thread::sleep(PAUSE);
    }
}

/// Returns whether it has stopped in time. Its process ends a moment later.
fn ask_to_stop(service: &ScHandle) -> Result<bool> {
    let started = Instant::now();
    while started.elapsed() < TIME {
        match status(service)?.dwCurrentState {
            SERVICE_STOPPED => return Ok(true),
            SERVICE_STOP_PENDING => {}
            _ => {
                let mut status = SERVICE_STATUS::default();
                // SAFETY: the service is open with this right, and the structure outlives the call.
                let result =
                    unsafe { ControlService(service.raw(), SERVICE_CONTROL_STOP, &raw mut status) };
                match result.context("stop the service") {
                    Err(error) if error.is(ERROR_SERVICE_NOT_ACTIVE) => return Ok(true),
                    // It is starting or stopping just now.
                    Err(error) if error.is(ERROR_SERVICE_CANNOT_ACCEPT_CTRL) => {}
                    result => result?,
                }
            }
        }
        thread::sleep(PAUSE);
    }
    Ok(false)
}

fn wait_for_the_end(service: &ScHandle) -> Result<bool> {
    let started = Instant::now();
    while started.elapsed() < TIME {
        if status(service)?.dwCurrentState == SERVICE_STOPPED {
            return Ok(true);
        }
        thread::sleep(PAUSE);
    }
    Ok(false)
}

fn write_actions(service: &ScHandle, forget: u32, actions: &[(SC_ACTION_TYPE, u32)]) -> Result<()> {
    let mut actions: Vec<SC_ACTION> = actions
        .iter()
        .map(|(kind, delay)| SC_ACTION {
            Type: *kind,
            Delay: *delay,
        })
        .collect();
    let mut all = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: forget,
        // Null leaves them as they are, and without these kinds of actions nobody uses them.
        lpRebootMsg: PWSTR::null(),
        lpCommand: PWSTR::null(),
        cActions: u32::try_from(actions.len()).unwrap_or(0),
        // Not null, also for an empty list. Then Windows forgets the old one.
        lpsaActions: actions.as_mut_ptr(),
    };
    // SAFETY: this is the structure for this level, and the list still lives.
    unsafe { change(service, SERVICE_CONFIG_FAILURE_ACTIONS, &mut all) }
}

/// # Safety
///
/// `T` must be the structure for this level, and what it points to must live.
unsafe fn change<T>(service: &ScHandle, level: SERVICE_CONFIG, value: &mut T) -> Result<()> {
    let value = std::ptr::from_mut(value).cast_const().cast();
    // SAFETY: the service is open with every right, and the caller promises the rest.
    unsafe { ChangeServiceConfig2W(service.raw(), level, Some(value)) }
        .context("change the service")
}

/// A structure that Windows has written, with the texts that it points to behind it. The type of
/// the elements makes it start where every such structure may start.
struct Answer(Vec<u64>);

impl Answer {
    /// `ask` gets the memory, its size in bytes, and the place for the size that Windows needs.
    fn of(
        what: &'static str,
        ask: impl Fn(*mut u8, u32, *mut u32) -> windows::core::Result<()>,
    ) -> Result<Self> {
        let mut memory = vec![0_u64; 64];
        loop {
            let mut needed = 0;
            let size = u32::try_from(size_of_val(memory.as_slice())).unwrap_or(u32::MAX);
            match ask(memory.as_mut_ptr().cast(), size, &raw mut needed).context(what) {
                Ok(()) => return Ok(Self(memory)),
                Err(error) if error.is(ERROR_INSUFFICIENT_BUFFER) && needed > size => {
                    memory = vec![0; (needed as usize).div_ceil(size_of::<u64>())];
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// # Safety
    ///
    /// Windows must have written a `T`.
    unsafe fn get<T>(&self) -> &T {
        // SAFETY: the caller promises that it is there. It is not larger than the memory, or the
        // call would not have succeeded.
        unsafe { &*self.0.as_ptr().cast::<T>() }
    }
}

/// Texts in one piece, each with a 0 at the end, and another 0 behind the last one.
struct List(Vec<u16>);

impl List {
    fn new(texts: &[impl AsRef<OsStr>]) -> Result<Self> {
        let mut units = Vec::new();
        for text in texts {
            units.extend(Wide::new(text)?.units());
        }
        // An empty list needs two as well.
        units.extend([0, 0]);
        Ok(Self(units))
    }

    fn pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }

    fn pwstr(&mut self) -> PWSTR {
        PWSTR(self.0.as_mut_ptr())
    }
}

/// Reads such a list.
///
/// # Safety
///
/// The pointer must be null or lead to one.
unsafe fn texts(mut next: PWSTR) -> Vec<OsString> {
    let mut texts = Vec::new();
    loop {
        // SAFETY: null, or the beginning of a text in the list, or the 0 at its end.
        let text = unsafe { from_pwstr(next) };
        if text.is_empty() {
            return texts;
        }
        let length = text.encode_wide().count();
        texts.push(text);
        // SAFETY: behind the 0 of this text comes the next one, or the 0 at the end of the list.
        next = PWSTR(unsafe { next.0.add(length).add(1) });
    }
}

/// The access list as text.
///
/// # Safety
///
/// The pointer must lead to a security descriptor.
unsafe fn access_of(descriptor: PSECURITY_DESCRIPTOR) -> Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller promises a security descriptor, and `text` outlives the call.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &raw mut text,
            None,
        )
    }
    .context("write an access list as text")?;
    // SAFETY: the result is freed with `LocalFree`, and nobody else has it.
    let _memory = unsafe { LocalMem::own(text.0.cast()) };
    // SAFETY: Windows has written a text with a 0 at the end, and `_memory` still lives.
    Ok(unsafe { from_pwstr(text) }.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests;
