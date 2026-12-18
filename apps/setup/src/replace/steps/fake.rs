//! A PC that exists only in a registry in memory and in a folder of the test.

use super::{Pc, Started, Who};
use crate::replace::previous;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tasklumen_ipc::names::{PRODUCT, file, registry, task};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::file::{sha256, sha256_of};
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_ipc::win::replacement::{Obstacle, Replacement, obstacle};
use tasklumen_ipc::win::testing::FakeRegistry;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_PROCESS_ABORTED,
    ERROR_SERVICE_DISABLED,
};
use windows::Win32::System::Registry::REG_EXPAND_SZ;

/// Windows keeps its list of tasks in the same part of the registry as the rest. So a power cut
/// cannot lose a task and keep something later.
pub(in crate::replace) const TASKS: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\Tasklumen";

/// An installation, and two tools that can stand in for Windows Task Manager.
pub(in crate::replace) struct Files(tempfile::TempDir);

impl Files {
    pub(in crate::replace) fn new() -> Self {
        let files = Self(tempfile::tempdir().unwrap());
        let version = AppVersion::new("1.0.0").unwrap();
        let app = files.install().version_folder(&version).join(file::APP);
        for file in [files.install().launcher(), app, files.tool(), files.other()] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, file.to_str().unwrap()).unwrap();
        }
        files
    }

    pub(in crate::replace) fn install(&self) -> Install {
        Install::at(self.0.path().join(PRODUCT))
    }

    pub(in crate::replace) fn tool(&self) -> PathBuf {
        self.0.path().join(r"my tools\procexp64.exe")
    }

    pub(in crate::replace) fn other(&self) -> PathBuf {
        self.0.path().join(r"other\systeminformer.exe")
    }

    pub(in crate::replace) fn expand(&self, text: &str) -> String {
        text.replace("%TOOLS%", self.0.path().to_str().unwrap())
    }

    pub(in crate::replace) fn hash_of_the_launcher(&self) -> [u8; 32] {
        sha256_of(&fs::read(self.install().launcher()).unwrap()).unwrap()
    }
}

/// When another tool writes its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::replace) enum Moment {
    Tasks,
    LiveTest,
    Guard,
}

/// What is wrong with this PC.
#[derive(Default)]
pub(in crate::replace) struct Manners {
    /// The launcher does not run for this one.
    pub(in crate::replace) blocked: Cell<Option<Who>>,
    /// Windows starts our launcher, but that would not open Tasklumen.
    pub(in crate::replace) says_no_to: Cell<Option<Who>>,
    /// This program is there but does not run.
    pub(in crate::replace) does_not_run: RefCell<Option<PathBuf>>,
    /// An option of Windows that nobody has looked at makes it start this.
    pub(in crate::replace) starts_instead: RefCell<Option<PathBuf>>,
    /// We may start nothing that way, whatever it is.
    pub(in crate::replace) starts_nothing: Cell<bool>,
    pub(in crate::replace) no_scheduler: Cell<bool>,
    /// Something keeps the guard from reading the launcher.
    pub(in crate::replace) blind_guard: Cell<bool>,
    pub(in crate::replace) another_tool: RefCell<Option<(Moment, Value)>>,
}

pub(in crate::replace) struct FakePc<'a, R> {
    pub(in crate::replace) files: &'a Files,
    install: Install,
    pub(in crate::replace) machine: R,
    /// What 32-bit programs see, if that is something else.
    pub(in crate::replace) other_view: Option<R>,
    pub(in crate::replace) user: FakeRegistry,
    pub(in crate::replace) manners: Manners,
}

impl<'a, R: Registry> FakePc<'a, R> {
    pub(in crate::replace) fn new(files: &'a Files, machine: R) -> Self {
        Self {
            files,
            install: files.install(),
            machine,
            other_view: None,
            user: FakeRegistry::new(),
            manners: Manners::default(),
        }
    }

    /// Writes what Windows has from the beginning, and what setup has written when Tasklumen was
    /// installed.
    pub(in crate::replace) fn install_it(&self) {
        let (list_of_tasks, _) = TASKS.rsplit_once('\\').unwrap();
        self.machine
            .create_key(list_of_tasks, Lasting::Always)
            .unwrap();
        let folder = self.install.folder().to_str().unwrap();
        self.write(
            registry::MACHINE,
            registry::INSTALL_DIR,
            &Value::from_text(folder),
        );
        self.write(
            registry::MACHINE,
            registry::CURRENT_VERSION,
            &Value::from_text("1.0.0"),
        );
    }

    pub(in crate::replace) fn write(&self, key: &str, name: &str, value: &Value) {
        self.machine.create_key(key, Lasting::Always).unwrap();
        self.machine.write(key, name, value).unwrap();
    }

    pub(in crate::replace) fn debugger(&self) -> Option<Value> {
        let key = registry::TASK_MANAGER_OPTIONS;
        self.machine.read(key, registry::DEBUGGER).unwrap()
    }

    pub(in crate::replace) fn set_debugger(&self, value: &Value) {
        self.write(registry::TASK_MANAGER_OPTIONS, registry::DEBUGGER, value);
    }

    /// Which launchers the registered guard accepts.
    pub(in crate::replace) fn guard_accepts(&self) -> Option<Vec<u8>> {
        let hashes = self.machine.read(TASKS, task::GUARD).unwrap();
        hashes.map(|hashes| hashes.data)
    }

    /// The whole registry except what setup remembers about itself.
    pub(in crate::replace) fn everything(&self) -> BTreeMap<String, Option<Value>> {
        let mut found = BTreeMap::new();
        collect(&self.machine, "SOFTWARE", &mut found);
        found.retain(|path, _| !path.starts_with(registry::REPLACEMENT));
        found
    }

    /// Nothing happens here any more if the test has ended the program.
    fn is_alive(&self) -> Result<()> {
        self.machine.read("", "").map(drop)
    }

    fn scheduler(&self) -> Result<()> {
        self.is_alive()?;
        if self.manners.no_scheduler.get() {
            return Err(WinError::new("reach the scheduler", ERROR_SERVICE_DISABLED));
        }
        Ok(())
    }

    fn another_tool(&self, now: Moment) {
        let mut tool = self.manners.another_tool.borrow_mut();
        if let Some((_, value)) = tool.take_if(|(moment, _)| *moment == now) {
            self.set_debugger(&value);
        }
    }

    fn runs(&self, program: &Path) -> Result<()> {
        if self.manners.does_not_run.borrow().as_deref() == Some(program) {
            return Err(WinError::new("start a program", ERROR_ACCESS_DENIED));
        }
        Ok(())
    }
}

fn collect(from: &impl Registry, key: &str, found: &mut BTreeMap<String, Option<Value>>) {
    found.insert(key.to_owned(), None);
    for name in from.values(key).unwrap() {
        let value = from.read(key, &name).unwrap();
        found.insert(format!(r"{key}\:{name}"), value);
    }
    for name in from.keys(key).unwrap() {
        collect(from, &format!(r"{key}\{name}"), found);
    }
}

impl<R: Registry> Pc for FakePc<'_, R> {
    type Machine = R;

    fn views(&self) -> [&R; 2] {
        [
            &self.machine,
            self.other_view.as_ref().unwrap_or(&self.machine),
        ]
    }

    fn install(&self) -> &Install {
        &self.install
    }

    fn obstacle(&self, agreed: Option<[u8; 32]>) -> Result<Option<Obstacle>> {
        self.is_alive()?;
        obstacle(&self.machine, &self.user, &self.install, false, agreed)
    }

    fn self_check(&self, who: Who) -> Result<()> {
        self.is_alive()?;
        if self.manners.blocked.get() == Some(who) {
            return Err(WinError::new("run the launcher", ERROR_ACCESS_DENIED));
        }
        Ok(())
    }

    fn live_test(&self, who: Who) -> Result<()> {
        self.another_tool(Moment::LiveTest);
        self.self_check(who)?;
        let is_ours = self.what_starts()? == Started::Launcher;
        if !is_ours || self.manners.says_no_to.get() == Some(who) {
            return Err(WinError::new("test it", ERROR_INVALID_FUNCTION));
        }
        Ok(())
    }

    fn what_starts(&self) -> Result<Started> {
        self.is_alive()?;
        if self.manners.starts_nothing.get() {
            return Err(WinError::new("start a program", ERROR_ACCESS_DENIED));
        }
        if let Some(program) = &*self.manners.starts_instead.borrow() {
            return Ok(Started::Other(program.clone()));
        }
        let Some(value) = self
            .machine
            .read(registry::TASK_MANAGER_OPTIONS, registry::DEBUGGER)?
        else {
            return Ok(Started::TaskManager);
        };
        let line = match previous::text(&value) {
            Some(line) if value.kind == REG_EXPAND_SZ.0 => self.files.expand(&line),
            Some(line) if !line.is_empty() => line,
            _ => return Ok(Started::TaskManager),
        };
        let program = previous::program(&line, &[]);
        let program = program.ok_or(WinError::new("start a program", ERROR_FILE_NOT_FOUND))?;
        self.runs(&program)?;
        Ok(if program == self.install.launcher() {
            Started::Launcher
        } else {
            Started::Other(program)
        })
    }

    fn is_gone(&self, value: &Value) -> bool {
        previous::is_gone(value, |text| Ok(self.files.expand(text)))
    }

    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()> {
        self.scheduler()?;
        self.machine.create_key(TASKS, Lasting::Always)?;
        let hashes = Value::from_bytes(launchers.as_flattened());
        self.machine.write(TASKS, task::GUARD, &hashes)?;
        self.machine.write(TASKS, task::CHECK, &hashes)?;
        self.another_tool(Moment::Tasks);
        Ok(())
    }

    fn remove_tasks(&self) -> Result<()> {
        self.scheduler()?;
        for name in self.machine.values(TASKS)? {
            self.machine.delete(TASKS, &name)?;
        }
        self.machine.delete_empty_key(TASKS).map(drop)
    }

    fn run_guard(&self) -> Result<()> {
        self.scheduler()?;
        self.another_tool(Moment::Guard);
        let what = "run the guard";
        let hashes = self.machine.read(TASKS, task::GUARD)?;
        let hashes = hashes.ok_or(WinError::new(what, ERROR_FILE_NOT_FOUND))?;
        let launcher = fs::File::open(self.install.launcher()).ok();
        let hash = launcher.and_then(|launcher| sha256(&launcher).ok());
        let is_healthy = hash.is_some_and(|hash| {
            hashes.data.chunks(32).any(|one| one == hash) && !self.manners.blind_guard.get()
        });
        if is_healthy {
            return Ok(());
        }
        if Replacement::of(&self.machine)? == Replacement::Ours {
            let key = registry::TASK_MANAGER_OPTIONS;
            self.machine.delete(key, registry::DEBUGGER)?;
        }
        Err(WinError::new(what, ERROR_INVALID_FUNCTION))
    }
}

/// A registry that fails when the test wants it.
pub(in crate::replace) struct Flaky<R> {
    pub(in crate::replace) registry: R,
    plan: Cell<Plan>,
    has_failed: Cell<bool>,
}

#[derive(Clone, Copy)]
enum Plan {
    Work,
    /// So many calls work. Then one fails, and those after it work again.
    FailOnce(usize),
    /// So many changes work. Then the program has ended.
    End(usize),
}

impl<R> Flaky<R> {
    pub(in crate::replace) fn new(registry: R) -> Self {
        Self {
            registry,
            plan: Cell::new(Plan::Work),
            has_failed: Cell::new(false),
        }
    }

    pub(in crate::replace) fn fail_once_after(&self, calls: usize) {
        self.plan.set(Plan::FailOnce(calls));
    }

    pub(in crate::replace) fn end_after(&self, changes: usize) {
        self.plan.set(Plan::End(changes));
    }

    /// From now on everything works. Returns whether something has failed until now.
    pub(in crate::replace) fn stop(&self) -> bool {
        self.plan.set(Plan::Work);
        self.has_failed.take()
    }

    fn look(&self) -> Result<&R> {
        self.call(false)
    }

    fn change(&self) -> Result<&R> {
        self.call(true)
    }

    fn call(&self, changes: bool) -> Result<&R> {
        let plan = self.plan.get();
        let (next, fails) = match plan {
            Plan::Work => (plan, false),
            Plan::FailOnce(0) => (Plan::Work, true),
            Plan::FailOnce(left) => (Plan::FailOnce(left - 1), false),
            // It leaves the same behind wherever it ends between two changes.
            Plan::End(0) => (plan, changes || self.has_failed.get()),
            Plan::End(left) => (Plan::End(left - usize::from(changes)), false),
        };
        self.plan.set(next);
        if fails {
            self.has_failed.set(true);
            return Err(WinError::new("the end of the test", ERROR_PROCESS_ABORTED));
        }
        Ok(&self.registry)
    }
}

impl<R: Registry> Registry for Flaky<R> {
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>> {
        self.look()?.read(key, name)
    }

    fn write(&self, key: &str, name: &str, value: &Value) -> Result<()> {
        self.change()?.write(key, name, value)
    }

    fn delete(&self, key: &str, name: &str) -> Result<()> {
        self.change()?.delete(key, name)
    }

    fn create_key(&self, key: &str, lasting: Lasting) -> Result<bool> {
        self.change()?.create_key(key, lasting)
    }

    fn delete_empty_key(&self, key: &str) -> Result<bool> {
        self.change()?.delete_empty_key(key)
    }

    fn keys(&self, key: &str) -> Result<Vec<String>> {
        self.look()?.keys(key)
    }

    fn values(&self, key: &str) -> Result<Vec<String>> {
        self.look()?.values(key)
    }

    fn flush(&self, key: &str) -> Result<()> {
        self.change()?.flush(key)
    }
}
