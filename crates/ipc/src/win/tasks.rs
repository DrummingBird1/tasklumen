//! The two scheduled tasks that watch the launcher while Tasklumen stands in for Windows Task
//! Manager. Setup registers them.

use super::clock;
use super::error::{Context, Result, WinError};
use super::handle::Com;
use super::registry::Hive;
use super::replacement::Replacement;
use crate::names::task;
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, SCHED_E_ALREADY_RUNNING, SCHED_S_TASK_HAS_NOT_RUN,
    SCHED_S_TASK_QUEUED, SCHED_S_TASK_RUNNING,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, IRunningTask, ITaskFolder, ITaskService, TASK_STATE_QUEUED,
    TASK_STATE_RUNNING, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

/// The Task Scheduler of this PC, with the rights of this process.
#[derive(Debug)]
pub struct Scheduler {
    service: ITaskService,
    /// After the service, because that needs it.
    _com: Com,
}

impl Scheduler {
    pub fn connect() -> Result<Self> {
        let what = "reach the Task Scheduler";
        let com = Com::new()?;
        // SAFETY: COM is ready on this thread as long as `com` lives.
        let service: ITaskService =
            unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }
                .context(what)?;
        let empty = VARIANT::default();
        // SAFETY: four empty values mean this PC and the user of this process.
        unsafe { service.Connect(&empty, &empty, &empty, &empty) }.context(what)?;
        Ok(Self { service, _com: com })
    }

    pub fn service(&self) -> &ITaskService {
        &self.service
    }

    /// `None`: there is no such folder.
    pub fn folder(&self, path: &str) -> Result<Option<ITaskFolder>> {
        // SAFETY: the service is connected.
        existing(unsafe { self.service.GetFolder(&BSTR::from(path)) })
    }

    /// One of [`task`]. `None`: there is no such task.
    pub fn task(&self, name: &str) -> Result<Option<IRegisteredTask>> {
        let Some(folder) = self.folder(task::FOLDER)? else {
            return Ok(None);
        };
        // SAFETY: the folder belongs to a service that is connected.
        existing(unsafe { folder.GetTask(&BSTR::from(name)) })
    }

    /// Starts one of our tasks now. `None`: something else has started it a moment ago, and Windows
    /// does not run it twice at the same time.
    pub fn run(&self, name: &str) -> Result<Option<Running<'_>>> {
        let what = "run a scheduled task";
        let found = self.task(name)?;
        let found = found.ok_or(WinError::new(what, ERROR_FILE_NOT_FOUND))?;
        // SAFETY: the task belongs to a service that is connected. It takes no arguments.
        match unsafe { found.Run(&VARIANT::default()) } {
            Ok(task) => Ok(Some(Running {
                task,
                _scheduler: self,
            })),
            Err(error) if error.code() == SCHED_E_ALREADY_RUNNING => Ok(None),
            Err(error) => Err(error).context(what),
        }
    }

    /// What one of our tasks returned when it last ended. 0 is good. `None`: that has not happened
    /// yet, it runs at this moment, or there is no such task.
    pub fn last_result(&self, name: &str) -> Result<Option<u32>> {
        let Some(found) = self.task(name)? else {
            return Ok(None);
        };
        // SAFETY: the task belongs to a service that is connected.
        let result = unsafe { found.LastTaskResult() }.context("read the result of a task")?;
        let none = [
            SCHED_S_TASK_HAS_NOT_RUN.0,
            SCHED_S_TASK_QUEUED.0,
            SCHED_S_TASK_RUNNING.0,
        ];
        Ok((!none.contains(&result)).then(|| result.cast_unsigned()))
    }
}

/// A task that was started with [`Scheduler::run`].
#[derive(Debug)]
pub struct Running<'a> {
    task: IRunningTask,
    /// Without it nobody may touch the task, not even to give it back.
    _scheduler: &'a Scheduler,
}

impl Running<'_> {
    /// Whether it still runs, or waits until it can.
    pub fn is_running(&self) -> bool {
        // SAFETY: the task belongs to a service that is connected.
        let state = unsafe { self.task.Refresh().and_then(|()| self.task.State()) };
        // One that has ended is an error.
        matches!(state, Ok(TASK_STATE_QUEUED | TASK_STATE_RUNNING))
    }
}

fn existing<T>(found: windows::core::Result<T>) -> Result<Option<T>> {
    match found.context("look for a scheduled task") {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) || error.is(ERROR_PATH_NOT_FOUND) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Starts [`crate::names::task::GUARD`], which every user may do. It removes our value from the
/// registry if the launcher is missing or cannot run, and else does nothing.
///
/// Returns as soon as the value is gone. `false`: it is still there when the time is over.
pub fn run_guard(timeout: Duration) -> Result<bool> {
    let machine = Hive::machine();
    let is_gone = || Ok(Replacement::of(&machine)? != Replacement::Ours);
    if is_gone()? {
        return Ok(true);
    }
    let start = clock::now();
    Scheduler::connect()?.run(task::GUARD)?;
    // Whether it still runs does not matter: Windows may need a moment before it says so.
    while clock::now().since(start) < timeout {
        if is_gone()? {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(50));
    }
    is_gone()
}

/// What the launcher returned when [`crate::names::task::CHECK`] last started it, at the sign-in of
/// some user. 0 is good. `None`: that has not happened yet, or there is no such task.
pub fn last_check() -> Result<Option<u32>> {
    Scheduler::connect()?.last_result(task::CHECK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_exist_is_no_error() {
        let scheduler = Scheduler::connect().unwrap();
        assert!(scheduler.folder("\\").unwrap().is_some());
        assert!(
            scheduler
                .folder(r"\Tasklumen\No such folder")
                .unwrap()
                .is_none()
        );
        assert!(scheduler.task("No such task").unwrap().is_none());
        assert!(scheduler.run("No such task").is_err());
        assert_eq!(scheduler.last_result("No such task"), Ok(None));
    }
}
