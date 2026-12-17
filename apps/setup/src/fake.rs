//! A PC in memory. It can stop after any change, as a PC does when the power goes, and it checks
//! at every change what must always be true.

mod disk;
mod package;
mod registry;

pub use self::package::{Package, order, version};

use self::disk::Files;
use self::package::BIGGER;
use self::registry::Machine;
use crate::files;
use crate::install::{self, Done};
use crate::journal::{Journal, Operation};
use crate::problem::Problem;
use crate::register;
use crate::system::{App, Doing, Question, System};
use crate::upgrade;
use std::cell::{Cell, RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::names::{self, file};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::file::sha256_of;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::registry::Registry;
use tasklumen_update::win::proof::NotProven;
use windows::Win32::Foundation::{ERROR_DISK_FULL, ERROR_NOT_FOUND, ERROR_PROCESS_ABORTED};

/// Where a downloaded setup runs from.
const DOWNLOAD: &str = r"C:\Users\somebody\Downloads\tasklumen-setup.exe";

/// Counts the changes of everything.
#[derive(Default)]
pub struct Clock {
    done: Cell<usize>,
    /// After so many changes nothing works any more.
    stop: Cell<Option<usize>>,
    /// Only this change fails.
    fail: Cell<Option<usize>>,
    /// How often the registry was saved.
    saves: Cell<usize>,
}

impl Clock {
    fn look(&self) -> Result<()> {
        if self.stop.get().is_some_and(|stop| self.done.get() >= stop) {
            return Err(WinError::new("the end of the test", ERROR_PROCESS_ABORTED));
        }
        Ok(())
    }

    fn change(&self) -> Result<()> {
        self.look()?;
        self.done.set(self.done.get() + 1);
        if self.fail.get() == Some(self.done.get()) {
            return Err(WinError::new("the error of the test", ERROR_DISK_FULL));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub program: PathBuf,
    pub rights: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tasks {
    /// The launchers that the guard accepts.
    pub launchers: Vec<[u8; 32]>,
    pub number: usize,
}

/// Everything that is neither a file nor in the registry. It is on the disk at once.
#[derive(Clone, Debug, Default)]
pub struct Rest {
    pub service: Option<Service>,
    service_runs: bool,
    pub tasks: Option<Tasks>,
    /// Windows starts the launcher instead of its Task Manager.
    pub replacement: bool,
    pub shortcut: bool,
    pub app: Option<App>,
    pub user_data: bool,
}

/// How this PC behaves.
#[derive(Clone, Debug)]
pub struct Manners {
    /// Somebody is signed in here.
    pub has_shell: bool,
    pub silent: bool,
    /// The app does not close.
    pub app_stays: bool,
    /// Something starts the app again as soon as it has closed.
    pub app_returns: bool,
    pub replacement_stays: bool,
    /// What the user says to every question.
    pub answer: bool,
}

/// Everything that stays after the next start of Windows, by its name. The result of the last setup
/// is not in it, because it names the time and the reason of a failure.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot(pub BTreeMap<String, String>);

impl Snapshot {
    /// What is not the same in both, for the message of a test.
    pub fn differences(&self, wanted: &Self) -> String {
        let names: BTreeSet<_> = self.0.keys().chain(wanted.0.keys()).collect();
        let lines = names.into_iter().filter_map(|name| {
            let (is, wanted) = (self.0.get(name), wanted.0.get(name));
            (is != wanted).then(|| format!("{name} is {is:?}, not {wanted:?}\n"))
        });
        lines.collect()
    }
}

pub struct FakePc {
    install: Install,
    own_image: PathBuf,
    /// The file of the running setup program, whatever its name is by now.
    own_file: Option<u64>,
    clock: Rc<Clock>,
    pub files: Files,
    pub machine: Machine,
    pub rest: RefCell<Rest>,
    pub manners: RefCell<Manners>,
    /// The version whose setup program is at work.
    acting: RefCell<Option<AppVersion>>,
    waited: Cell<Duration>,
    pub asked: RefCell<Vec<String>>,
}

impl FakePc {
    /// With Windows and nothing of ours. Somebody has just started the download.
    #[allow(clippy::new_without_default, reason = "this PC has a history")]
    pub fn new() -> Self {
        let clock = Rc::new(Clock::default());
        let files = Files::new(Rc::clone(&clock));
        let machine = Machine::new(Rc::clone(&clock));
        let rest = Rest {
            user_data: true,
            ..Rest::default()
        };
        let manners = Manners {
            has_shell: true,
            silent: false,
            app_stays: false,
            app_returns: false,
            replacement_stays: false,
            answer: false,
        };
        Self::of(files, machine, rest, manners)
    }

    /// This version was installed and runs, also instead of Windows Task Manager. Its own setup
    /// program is at work now.
    pub fn with(text: &str, package: &Package) -> Self {
        let pc = Self::new();
        let own = version(text);
        let done = install::run(&pc, &own, &package.files(), order(text), Some(true));
        assert_eq!(done, Ok(Done::Installed));
        assert_eq!(install::start(&pc, &own), Ok(true));
        pc.turn_replacement_on();
        pc.after_crash()
    }

    /// As the setup program of the version in use does it.
    pub fn turn_replacement_on(&self) {
        let launcher = self.text(&self.install.launcher()).unwrap();
        self.rest.borrow_mut().replacement = true;
        let hash = sha256_of(launcher.as_bytes()).unwrap();
        self.acting
            .replace(upgrade::installed(&self.machine).unwrap());
        self.register_tasks(&[hash]).unwrap();
        self.acting.replace(None);
    }

    /// What every setup does before anything else: the folder is there and the lock is taken.
    fn of(files: Files, machine: Machine, rest: Rest, manners: Manners) -> Self {
        let clock = Rc::new(Clock::default());
        let install = Install::at(PathBuf::from(r"C:\Program Files").join(names::PRODUCT));
        let pc = Self {
            own_image: DOWNLOAD.into(),
            own_file: None,
            files: files.with_clock(Rc::clone(&clock)),
            machine: machine.with_clock(Rc::clone(&clock)),
            clock,
            install,
            rest: RefCell::new(rest),
            manners: RefCell::new(manners),
            acting: RefCell::default(),
            waited: Cell::default(),
            asked: RefCell::default(),
        };
        pc.files.open(pc.install.folder());
        pc
    }

    fn next(&self, files: Files, machine: Machine, rest: Rest) -> Self {
        let mut pc = Self::of(files, machine, rest, self.manners.borrow().clone());
        // The app and Settings > Apps start the setup program of the version in use.
        if let Ok(Some(version)) = upgrade::installed(&pc.machine) {
            let setup = pc.path(&version, file::SETUP);
            if pc.text(&setup).is_some() {
                pc.own_file = Some(pc.files.start(&setup));
                pc.own_image = setup;
            }
        }
        pc
    }

    /// This setup has ended. Everything else goes on, and another setup starts.
    pub fn after_crash(&self) -> Self {
        let rest = self.rest.borrow().clone();
        let files = self.files.copy();
        files.end_file(self.own_file);
        self.next(files, self.machine.copy(), rest)
    }

    /// Every state in which the PC can be when the power went now and came back.
    pub fn after_power_cut(&self) -> Vec<Self> {
        let mut states = Vec::new();
        for files in self.files.after_power_cut() {
            for machine in self.machine.after_power_cut() {
                let mut rest = self.rest.borrow().clone();
                rest.service_runs = false;
                rest.app = None;
                states.push(self.next(files.copy(), machine, rest));
            }
        }
        states
    }

    /// Windows has been started again without any harm.
    pub fn after_restart(&self) -> Self {
        self.after_power_cut().pop().unwrap()
    }

    /// After so many more changes nothing works any more.
    pub fn stop_after(&self, changes: usize) {
        self.clock.stop.set(Some(self.clock.done.get() + changes));
    }

    pub fn has_stopped(&self) -> bool {
        self.clock.look().is_err()
    }

    /// The change with this number fails, and no other one.
    pub fn fail_at(&self, change: usize) {
        self.clock.fail.set(Some(self.clock.done.get() + change));
    }

    pub fn has_failed(&self) -> bool {
        self.clock
            .fail
            .get()
            .is_some_and(|change| self.clock.done.get() >= change)
    }

    pub fn path(&self, version: &AppVersion, name: &str) -> PathBuf {
        self.install.version_folder(version).join(name)
    }

    fn text(&self, path: &Path) -> Option<String> {
        self.files.text(path)
    }

    pub fn snapshot(&self) -> Snapshot {
        let rest = self.rest.borrow();
        let mut all = self.files.after_restart();
        all.extend(self.machine.everything());
        for (name, value) in [
            ("the service", format!("{:?}", rest.service)),
            ("the tasks", format!("{:?}", rest.tasks)),
            ("the replacement", rest.replacement.to_string()),
            ("the shortcut", rest.shortcut.to_string()),
        ] {
            all.insert(name.to_owned(), value);
        }
        let result = format!(r"\{}", names::registry::LAST_RESULT);
        all.retain(|name, _| !name.ends_with(&result));
        Snapshot(all)
    }

    /// One change of something that is neither a file nor in the registry.
    fn change(&self) -> Result<RefMut<'_, Rest>> {
        self.clock.change()?;
        Ok(self.rest.borrow_mut())
    }

    /// The bigger version has one of something more.
    fn one_more(&self) -> usize {
        let acting = self.acting.borrow();
        usize::from(acting.as_ref() == Some(&version(BIGGER)))
    }

    /// The task that guards the launcher may look at any time. If it does not know the launcher, it
    /// turns the replacement off.
    fn check_guard(&self) {
        let rest = self.rest.borrow();
        let launcher = self.text(&self.install.launcher());
        if let Some(launcher) = launcher.filter(|_| rest.replacement) {
            let hash = sha256_of(launcher.as_bytes()).unwrap();
            let tasks = rest.tasks.as_ref().expect("nobody guards the launcher");
            assert!(
                tasks.launchers.contains(&hash),
                "the guard does not know {launcher}"
            );
        }
    }

    /// As long as there is a way back, nobody touches the files of the version that it leads to.
    fn check_old_files(&self, path: &Path) {
        let Ok(Some(journal)) = Journal::read(&self.machine) else {
            return;
        };
        let has_way_back = match journal.operation {
            Operation::Undo => true,
            Operation::Upgrade => journal.step < upgrade::COMMIT,
            Operation::Install | Operation::Uninstall => false,
        };
        if let Some(old) = journal.old.filter(|_| has_way_back) {
            let folder = self.install.version_folder(&old);
            assert!(!path.starts_with(folder), "{} was touched", path.display());
        }
    }

    /// Windows relies on the launcher, and the launcher on the app. So if they have to be there,
    /// they are whole.
    pub fn check_promises(&self) {
        if self.rest.borrow().replacement {
            let launcher = self.text(&self.install.launcher());
            let launcher = launcher.expect("Windows has no task manager");
            assert!(
                launcher.starts_with(file::LAUNCHER),
                "Windows starts {launcher}"
            );
            let version = upgrade::installed(&self.machine).unwrap();
            let version = version.expect("the launcher has no app");
            files::check_version(self, &version).unwrap();
        }
    }
}

impl System for FakePc {
    type Machine = Machine;

    fn install(&self) -> &Install {
        &self.install
    }

    fn machine(&self) -> &Machine {
        &self.machine
    }

    fn unix_now(&self) -> i64 {
        1_790_000_000
    }

    fn pause(&self, time: Duration) {
        self.waited.set(self.waited.get() + time);
        assert!(
            self.waited.get() < Duration::from_secs(120),
            "setup waits for ever"
        );
        self.files.pause(time);
    }

    fn own_image(&self) -> &Path {
        &self.own_image
    }

    fn is_silent(&self) -> bool {
        self.manners.borrow().silent
    }

    fn doing(&self, _: Doing) {}

    fn ask(&self, question: Question) -> bool {
        self.asked.borrow_mut().push(format!("{question:?}"));
        assert!(self.asked.borrow().len() < 50, "setup asks for ever");
        let manners = self.manners.borrow();
        if manners.silent || !manners.answer {
            return false;
        }
        if question == Question::OtherCopy {
            // The user has closed it himself.
            self.rest.borrow_mut().app = None;
        }
        true
    }

    fn remove_lock(&self) -> Result<()> {
        self.files
            .remove_lock(&self.install.folder().join(file::LOCK))
    }

    fn self_check(&self, program: &Path) -> std::result::Result<(), Problem> {
        self.clock.look()?;
        match self.text(program) {
            Some(text) if !text.contains("broken") => Ok(()),
            _ => Err(Problem::SelfCheck(program.to_owned(), Some(1))),
        }
    }

    fn register(&self, version: &AppVersion) -> std::result::Result<(), Problem> {
        self.clock.look()?;
        let setup = self.path(version, file::SETUP);
        if self.text(&setup).is_none() {
            return Err(Problem::Damaged(setup));
        }
        self.acting.replace(Some(version.clone()));
        let result = register::run(self, version, order(version.as_str()));
        self.acting.replace(None);
        result
    }

    fn holders(&self, _: &Path) -> Vec<String> {
        vec!["reader.exe".to_owned()]
    }

    fn set_up_service(&self, program: &Path) -> Result<()> {
        let rights = 3 + self.one_more();
        self.change()?.service = Some(Service {
            program: program.to_owned(),
            rights,
        });
        self.machine.save_services()
    }

    fn service_program(&self) -> Result<Option<PathBuf>> {
        self.clock.look()?;
        let rest = self.rest.borrow();
        Ok(rest.service.as_ref().map(|service| service.program.clone()))
    }

    fn stop_service(&self) -> Result<()> {
        self.change()?.service_runs = false;
        for version in files::versions(self)? {
            self.files.end(&self.path(&version, file::SERVICE));
        }
        Ok(())
    }

    fn ask_service(&self, version: &AppVersion) -> std::result::Result<(), Problem> {
        let program = self.service_program()?;
        self.change()?.service_runs = true;
        let text = program.as_ref().and_then(|program| self.text(program));
        match (program, text) {
            (Some(program), Some(text)) if text.ends_with(version.as_str()) => {
                self.files.start(&program);
                Ok(())
            }
            (_, text) => Err(Problem::Service(format!("{text:?}"))),
        }
    }

    fn delete_service(&self) -> Result<()> {
        assert!(!self.rest.borrow().service_runs, "the service still runs");
        self.change()?.service = None;
        self.machine.save_services()
    }

    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()> {
        let number = 2 + self.one_more();
        {
            let mut rest = self.change()?;
            if rest.replacement {
                rest.tasks = Some(Tasks {
                    launchers: launchers.to_vec(),
                    number,
                });
            }
        }
        self.check_guard();
        Ok(())
    }

    fn remove_tasks(&self) -> Result<()> {
        self.change()?.tasks = None;
        Ok(())
    }

    fn check_launcher(&self) -> Result<()> {
        self.clock.look()?;
        match self.text(&self.install.launcher()) {
            Some(text) if !text.contains("blocked") => Ok(()),
            _ => Err(WinError::new("check the launcher", ERROR_NOT_FOUND)),
        }
    }

    fn turn_replacement_off(&self) -> std::result::Result<(), Problem> {
        if self.manners.borrow().replacement_stays {
            let error = WinError::new("turn off the replacement", ERROR_NOT_FOUND);
            return Err(error.into());
        }
        let mut rest = self.change()?;
        rest.replacement = false;
        rest.tasks = None;
        Ok(())
    }

    fn undo_unfinished_replacement(&self) -> std::result::Result<(), Problem> {
        Ok(self.clock.look()?)
    }

    fn write_shortcut(&self) -> Result<()> {
        self.change()?.shortcut = true;
        Ok(())
    }

    fn remove_shortcut(&self) -> Result<()> {
        self.change()?.shortcut = false;
        Ok(())
    }

    fn app(&self) -> Result<App> {
        self.clock.look()?;
        Ok(self.rest.borrow().app.clone().unwrap_or(App::Nobody))
    }

    fn app_status(&self) -> Option<AppStatus> {
        None
    }

    fn close_app(&self) -> Result<bool> {
        let manners = self.manners.borrow();
        if manners.app_stays || manners.app_returns {
            return Ok(manners.app_returns);
        }
        let app = self.change()?.app.take();
        if let Some(App::Installed(version)) = app {
            self.files.end(&self.path(&version, file::APP));
        }
        Ok(true)
    }

    fn start_app(&self, version: &AppVersion) -> std::result::Result<(), Problem> {
        if !self.manners.borrow().has_shell {
            let nobody = WinError::new("find the shell of the user", ERROR_NOT_FOUND);
            return Err(Problem::NoUser(nobody));
        }
        let program = self.path(version, file::APP);
        let mut rest = self.change()?;
        assert_eq!(rest.app, None, "there is only one app");
        self.files.start(&program);
        rest.app = Some(App::Installed(version.clone()));
        Ok(())
    }

    fn prove_app(
        &self,
        version: &AppVersion,
        _: Option<&AppStatus>,
    ) -> std::result::Result<(), Problem> {
        let is_running = self.app()? == App::Installed(version.clone());
        if !is_running {
            self.start_app(version)?;
        }
        match self.text(&self.path(version, file::APP)) {
            Some(text) if text.contains("blind") => Err(Problem::NotProven(NotProven::NoData)),
            _ => Ok(()),
        }
    }

    fn end_programs(&self, version: &AppVersion) -> Result<()> {
        let mut rest = self.change()?;
        if rest.app == Some(App::Installed(version.clone())) {
            rest.app = None;
        }
        for name in [file::APP, file::CLI] {
            self.files.end(&self.path(version, name));
        }
        Ok(())
    }

    fn remove_user_data(&self, version: &AppVersion) -> bool {
        let app = self.text(&self.path(version, file::APP));
        if !self.manners.borrow().has_shell || app.is_none() {
            return false;
        }
        match self.change() {
            Ok(mut rest) => rest.user_data = false,
            Err(_) => return false,
        }
        true
    }
}

/// What the app reads after its start about the last setup.
pub fn last_result(pc: &FakePc) -> Option<String> {
    let (key, name) = (names::registry::SETUP, names::registry::LAST_RESULT);
    pc.machine.text(key, name).unwrap()
}
