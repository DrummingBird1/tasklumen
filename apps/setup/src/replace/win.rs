//! The PC on which setup runs: its registry, its Task Scheduler, and what it starts.

use super::previous;
use super::steps::{Pc, Started, Who};
use super::tasks::{Account, Task, is_as_meant, tasks};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use tasklumen_ipc::names::{arg, exit, file, object, task};
use tasklumen_ipc::win::clock;
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::file::FileId;
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::registry::{Hive, Registry, Value};
use tasklumen_ipc::win::replacement::{Obstacle, Replacement, obstacle, safe_mode};
use tasklumen_ipc::win::sd::{TASK_FOLDER_SDDL, TASK_SDDL};
use tasklumen_ipc::win::shell::inbox::{ask_windows, test_replacement};
use tasklumen_ipc::win::shell::{self, Shell, Speed, start_as_user, start_with_our_rights};
use tasklumen_ipc::win::tasks::{Running, Scheduler};
use tasklumen_ipc::win::wide::{Wide, from_units};
use windows::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_TIMEOUT, ERROR_WRITE_FAULT,
};
use windows::Win32::Security::{OWNER_SECURITY_INFORMATION, TOKEN_ACCESS_MASK};
use windows::Win32::System::Environment::ExpandEnvironmentStringsForUserW;
use windows::Win32::System::TaskScheduler::{
    ITaskFolder, TASK_CREATE_OR_UPDATE, TASK_ENUM_HIDDEN, TASK_LOGON_GROUP,
    TASK_LOGON_SERVICE_ACCOUNT,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

/// The launcher ends its check itself after 10 seconds.
const SELF_CHECK: Duration = Duration::from_secs(12);
const LIVE_TEST: Duration = Duration::from_secs(5);
/// It waits 6 seconds if something holds the launcher, and starts it once.
const GUARD: Duration = Duration::from_secs(60);

pub(super) struct ThisPc<'a> {
    install: &'a Install,
    /// As 64-bit programs see it, and as 32-bit programs do.
    machine: [Hive; 2],
}

impl<'a> ThisPc<'a> {
    pub(super) fn new(install: &'a Install) -> Self {
        let machine = [Hive::machine(), Hive::machine_32()];
        Self { install, machine }
    }
}

impl Pc for ThisPc<'_> {
    type Machine = Hive;

    fn views(&self) -> [&Hive; 2] {
        self.machine.each_ref()
    }

    fn install(&self) -> &Install {
        self.install
    }

    fn obstacle(&self, agreed: Option<[u8; 32]>) -> Result<Option<Obstacle>> {
        // Administrator rights may come from another account than the one that is signed in.
        let user = match shell::find() {
            Shell::Medium(shell) => {
                let token = shell.token(TOKEN_ACCESS_MASK(0))?;
                Hive::user(&token.facts()?.user)
            }
            Shell::AlsoElevated => Hive::current_user(),
            Shell::Missing(error) => return Err(error),
        };
        let [machine, _] = self.views();
        obstacle(machine, &user, self.install, safe_mode(), agreed)
    }

    fn self_check(&self, who: Who) -> Result<()> {
        let what = "let the launcher check itself";
        let launcher = self.install.launcher();
        run(who, &launcher, &[arg::SELF_CHECK], SELF_CHECK, what)
    }

    fn live_test(&self, who: Who) -> Result<()> {
        let what = "open Tasklumen in place of Windows Task Manager";
        let nonce = random::nonce()?;
        let answer = Event::create(&object::self_test(nonce))?.event;
        match who {
            Who::Administrator => test_replacement(nonce, LIVE_TEST)?,
            Who::User => {
                let [machine, _] = self.views();
                let version = self.install.in_use(machine)?;
                let version = version.ok_or(WinError::new(what, ERROR_NOT_FOUND))?;
                let app = self.install.version_folder(&version).join(file::APP);
                let arguments = [arg::REPLACEMENT_TEST, &nonce.to_string()];
                run(who, &app, &arguments, LIVE_TEST, what)?;
            }
        }
        if answer.wait(Duration::ZERO)? {
            Ok(())
        } else {
            Err(WinError::new(what, ERROR_INVALID_FUNCTION))
        }
    }

    fn what_starts(&self) -> Result<Started> {
        // When this goes, the program ends without having run.
        let program = ask_windows(&[])?;
        which(program.process().image()?, self.install)
    }

    fn is_gone(&self, value: &Value) -> bool {
        previous::is_gone(value, expand)
    }

    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()> {
        let tasks = tasks(&system32()?, &self.install.launcher(), launchers)?;
        let scheduler = Scheduler::connect()?;
        let [machine, _] = self.views();
        if Replacement::of(machine)? != Replacement::Ours {
            // There is nothing to guard yet. So nothing stays that somebody else has put there.
            remove_folder(&scheduler)?;
        }
        let folder = our_folder(&scheduler)?;
        for task in &tasks {
            register(&scheduler, &folder, task)?;
        }
        clear(&folder, &tasks)
    }

    fn remove_tasks(&self) -> Result<()> {
        match Scheduler::connect() {
            Ok(scheduler) => remove_folder(&scheduler),
            // Somebody has turned that service off. This matters only if it knows a task of ours.
            Err(error) => {
                let [machine, _] = self.views();
                let folders = machine.keys(TASK_LIST)?;
                let is_ours = |name: &String| name.eq_ignore_ascii_case(name_of_our_folder());
                if folders.iter().any(is_ours) {
                    return Err(error);
                }
                Ok(())
            }
        }
    }

    fn run_guard(&self) -> Result<()> {
        let what = "run the guard task";
        let start = clock::now();
        let scheduler = Scheduler::connect()?;
        let mut guard: Option<Running> = None;
        while clock::now().since(start) < GUARD {
            if let Some(guard) = &guard {
                // Windows writes the result down a moment after the end.
                if !guard.is_running()
                    && let Some(code) = scheduler.last_result(task::GUARD)?
                {
                    return match code {
                        exit::OK => Ok(()),
                        code => Err(WinError { what, code }),
                    };
                }
            } else {
                // If one runs already, it may have begun before there was something to guard.
                guard = scheduler.run(task::GUARD)?;
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err(WinError::new(what, ERROR_TIMEOUT))
    }
}

fn which(image: PathBuf, install: &Install) -> Result<Started> {
    let found = FileId::of_path(&image).ok();
    let is = |path: &Path| found.is_some() && FileId::of_path(path).ok() == found;
    Ok(if is(&install.launcher()) {
        Started::Launcher
    } else if is(&system32()?.join(file::TASK_MANAGER)) {
        Started::TaskManager
    } else {
        Started::Other(image)
    })
}

/// Starts one of our programs and expects that it soon ends with 0.
fn run(
    who: Who,
    program: &Path,
    arguments: &[&str],
    time: Duration,
    what: &'static str,
) -> Result<()> {
    let program = match who {
        Who::Administrator => start_with_our_rights(program, arguments, Speed::Normal)?,
        Who::User => start_as_user(&shell::find(), program, arguments, Speed::Normal)?,
    };
    if !program.wait(Some(time))? {
        let _ = program.terminate(1);
        return Err(WinError::new(what, ERROR_TIMEOUT));
    }
    match program.exit_code()? {
        Some(exit::OK) => Ok(()),
        _ => Err(WinError::new(what, ERROR_INVALID_FUNCTION)),
    }
}

/// Puts in the variables of the PC. What only one user has would not work for the others.
fn expand(text: &str) -> Result<String> {
    let text = Wide::new(text)?;
    let mut expanded = vec![0; 0x8000];
    // SAFETY: the text ends with a 0, Windows may write as many letters as `expanded` has, and
    // without a token it takes the variables of the PC.
    unsafe { ExpandEnvironmentStringsForUserW(None, text.pcwstr(), &mut expanded) }
        .context("replace the variables in a text")?;
    Ok(from_units(&expanded).to_string_lossy().into_owned())
}

/// Where the Task Scheduler keeps its folders. It can be read while that service is off.
const TASK_LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree";

/// Our folder in the Task Scheduler. Only administrators can change what is in it.
fn our_folder(scheduler: &Scheduler) -> Result<ITaskFolder> {
    let what = "create our folder in the Task Scheduler";
    if let Some(folder) = scheduler.folder(task::FOLDER)? {
        // SAFETY: the folder belongs to a service that is connected.
        let owner = unsafe { folder.GetSecurityDescriptor(OWNER_SECURITY_INFORMATION.0 as i32) };
        let owner = text(&owner.context("read who owns our folder in the Task Scheduler")?);
        // SYSTEM and the administrators. Any other owner could give himself every right.
        if ["O:SY", "O:BA"].iter().any(|ours| owner.starts_with(ours)) {
            // SAFETY: as above.
            unsafe { folder.SetSecurityDescriptor(&BSTR::from(TASK_FOLDER_SDDL), 0) }
                .context(what)?;
            return Ok(folder);
        }
        drop(folder);
        remove_folder(scheduler)?;
    }
    let name = BSTR::from(name_of_our_folder());
    let access = VARIANT::from(TASK_FOLDER_SDDL);
    // SAFETY: the folder belongs to a service that is connected.
    unsafe { root(scheduler)?.CreateFolder(&name, &access) }.context(what)
}

fn name_of_our_folder() -> &'static str {
    task::FOLDER.trim_start_matches('\\')
}

fn root(scheduler: &Scheduler) -> Result<ITaskFolder> {
    let what = "open the first folder of the Task Scheduler";
    let root = scheduler.folder("\\")?;
    root.ok_or(WinError::new(what, ERROR_PATH_NOT_FOUND))
}

/// Registers a task in place of an older one, and reads it back.
fn register(scheduler: &Scheduler, folder: &ITaskFolder, task: &Task) -> Result<()> {
    let what = "register a scheduled task";
    let logon = match task.account {
        Account::System => TASK_LOGON_SERVICE_ACCOUNT,
        Account::Users => TASK_LOGON_GROUP,
    };
    let meant = as_windows_writes_it(scheduler, &task.xml).context(what)?;
    // SAFETY: the folder belongs to a service that is connected. None of these accounts has a
    // password.
    let registered = unsafe {
        folder.RegisterTask(
            &BSTR::from(task.name),
            &BSTR::from(&task.xml),
            TASK_CREATE_OR_UPDATE.0,
            &VARIANT::from(task.account.sid()),
            &VARIANT::default(),
            logon,
            &VARIANT::from(TASK_SDDL),
        )
    };
    registered.context(what)?;

    let what = "read a scheduled task back";
    let damaged = WinError::new(what, ERROR_WRITE_FAULT);
    let registered = scheduler.task(task.name)?.ok_or(damaged)?;
    // SAFETY: the task belongs to a service that is connected.
    let is_enabled = unsafe { registered.Enabled() }.context(what)?.as_bool();
    // SAFETY: as above.
    let found = text(&unsafe { registered.Xml() }.context(what)?);
    let found = as_windows_writes_it(scheduler, &found).context(what)?;
    if is_enabled && is_as_meant(&found, &meant) {
        Ok(())
    } else {
        Err(damaged)
    }
}

/// The same definition with the order and the defaults of the Task Scheduler. Nothing is
/// registered.
fn as_windows_writes_it(scheduler: &Scheduler, xml: &str) -> windows::core::Result<String> {
    let mut written = BSTR::new();
    // SAFETY: the service is connected, 0 is the only flag that exists, and `written` outlives
    // the last call.
    unsafe {
        let definition = scheduler.service().NewTask(0)?;
        definition.SetXmlText(&BSTR::from(xml))?;
        definition.XmlText(&raw mut written)?;
    }
    Ok(text(&written))
}

fn text(text: &BSTR) -> String {
    String::from_utf16_lossy(text)
}

/// Deletes our folder with everything in it. No error if there is none.
fn remove_folder(scheduler: &Scheduler) -> Result<()> {
    let Some(folder) = scheduler.folder(task::FOLDER)? else {
        return Ok(());
    };
    clear(&folder, &[])?;
    let name = BSTR::from(name_of_our_folder());
    // SAFETY: the folder belongs to a service that is connected.
    unsafe { root(scheduler)?.DeleteFolder(&name, 0) }.context(REMOVE)
}

const REMOVE: &str = "remove a scheduled task";

/// Deletes all tasks except these, and all folders in this one.
fn clear(folder: &ITaskFolder, except: &[Task]) -> Result<()> {
    for name in names_of_tasks(folder).context(REMOVE)? {
        let found = text(&name);
        if !except
            .iter()
            .any(|task| found.eq_ignore_ascii_case(task.name))
        {
            // SAFETY: the folder belongs to a service that is connected.
            unsafe { folder.DeleteTask(&name, 0) }.context(REMOVE)?;
        }
    }
    for below in folders_in(folder).context(REMOVE)? {
        clear(&below, &[])?;
        // SAFETY: both folders belong to a service that is connected.
        unsafe { folder.DeleteFolder(&below.Name().context(REMOVE)?, 0) }.context(REMOVE)?;
    }
    Ok(())
}

fn names_of_tasks(folder: &ITaskFolder) -> windows::core::Result<Vec<BSTR>> {
    // SAFETY: the folder belongs to a service that is connected, and so do its tasks. Their
    // numbers begin with 1.
    unsafe {
        let tasks = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
        (1..=tasks.Count()?)
            .map(|number| tasks.get_Item(&VARIANT::from(number))?.Name())
            .collect()
    }
}

fn folders_in(folder: &ITaskFolder) -> windows::core::Result<Vec<ITaskFolder>> {
    // SAFETY: as above.
    unsafe {
        let folders = folder.GetFolders(0)?;
        (1..=folders.Count()?)
            .map(|number| folders.get_Item(&VARIANT::from(number)))
            .collect()
    }
}

#[cfg(test)]
mod tests;
