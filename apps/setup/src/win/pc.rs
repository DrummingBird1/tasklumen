//! The real PC, for everything that changes the installed copy.

use super::app::{self, Running};
use super::{disk, holders, programs, service, shortcut};
use crate::files;
use crate::lock::Lock;
use crate::problem::Problem;
use crate::register;
use crate::replace::{self, Now};
use crate::system::{App, Disk, Doing, Kind, Question, System};
use crate::ui::Ui;
use crate::uninstall;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::names::{PRODUCT, arg, exit, file};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::clock::unix_now;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::folders::common_start_menu;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::sd::{INSTALL_SDDL, LocalSd};
use tasklumen_update::order::Order;
use tasklumen_update::win::copy::is_portable;

type Outcome<T = ()> = std::result::Result<T, Problem>;

pub struct Pc<'a> {
    lock: Lock,
    machine: Hive,
    /// For every folder that setup creates.
    access: LocalSd,
    own_image: PathBuf,
    /// The version of this program.
    own: &'a AppVersion,
    ui: &'a dyn Ui,
    /// What opens since the replacement was turned off here.
    opens: RefCell<Option<Now>>,
}

impl<'a> Pc<'a> {
    /// Creates the install folder or checks it, and takes the lock. This program must have the
    /// rights of an administrator.
    pub fn take(own: &'a AppVersion, ui: &'a dyn Ui) -> Outcome<Self> {
        let install = Install::of_this_pc()?;
        let access = LocalSd::new(INSTALL_SDDL)?;
        disk::create_folder(install.folder(), &access)?;
        Ok(Self::with(Lock::take(install)?, access, own, ui)?)
    }

    /// For a part of the work of another setup, which has the lock and waits for this one.
    pub fn of_the_setup_that_waits(own: &'a AppVersion, ui: &'a dyn Ui) -> Outcome<Self> {
        let lock = Lock::of_the_setup_that_waits(Install::of_this_pc()?)?;
        Ok(Self::with(lock, LocalSd::new(INSTALL_SDDL)?, own, ui)?)
    }

    fn with(lock: Lock, access: LocalSd, own: &'a AppVersion, ui: &'a dyn Ui) -> Result<Self> {
        Ok(Self {
            lock,
            machine: Hive::machine(),
            access,
            own_image: Process::current()?.image()?,
            own,
            ui,
            opens: RefCell::default(),
        })
    }

    pub fn lock(&self) -> &Lock {
        &self.lock
    }

    /// What opens instead of Tasklumen since this setup has turned the replacement off.
    pub fn opens(&self) -> Option<Now> {
        self.opens.borrow().clone()
    }

    /// The last thing. If nothing is installed, our folder was there only for the lock.
    pub fn leave(&self) {
        // Without the lock another setup may be at work already.
        if self.lock.is_ours() {
            // An empty folder is no reason to say that something did not work.
            let _ = uninstall::leave_nothing(self);
        }
    }
}

impl Disk for Pc<'_> {
    fn kind(&self, path: &Path) -> Result<Kind> {
        disk::kind(path)
    }

    fn create_folder(&self, path: &Path) -> Outcome {
        disk::create_folder(path, &self.access)
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        disk::write_new(path, bytes)
    }

    fn read(&self, path: &Path, most: u64) -> Result<Vec<u8>> {
        disk::read(path, most)
    }

    fn sha256(&self, path: &Path) -> Result<Option<[u8; 32]>> {
        disk::sha256(path)
    }

    fn replace(&self, from: &Path, to: &Path) -> Result<()> {
        disk::replace(from, to)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        disk::rename(from, to)
    }

    fn remove(&self, path: &Path) -> Result<()> {
        disk::remove(path)
    }

    fn remove_folder(&self, path: &Path) -> Result<bool> {
        disk::remove_folder(path)
    }

    fn at_restart(&self, from: &Path, to: Option<&Path>) -> Result<()> {
        disk::at_restart(from, to)
    }

    fn is_in_use(&self, path: &Path) -> Result<bool> {
        disk::is_in_use(path)
    }

    fn folders(&self, path: &Path) -> Result<Vec<String>> {
        disk::folders(path)
    }
}

impl System for Pc<'_> {
    type Machine = Hive;

    fn install(&self) -> &Install {
        self.lock.install()
    }

    fn machine(&self) -> &Hive {
        &self.machine
    }

    fn unix_now(&self) -> i64 {
        unix_now()
    }

    fn pause(&self, time: Duration) {
        thread::sleep(time);
    }

    fn own_image(&self) -> &Path {
        &self.own_image
    }

    fn is_silent(&self) -> bool {
        self.ui.is_silent()
    }

    fn doing(&self, what: Doing) {
        self.ui.doing(what);
    }

    fn ask(&self, question: Question) -> bool {
        self.ui.ask(question)
    }

    fn remove_lock(&self) -> Result<()> {
        self.lock.remove()
    }

    fn self_check(&self, program: &Path) -> Outcome {
        programs::self_check(program)
    }

    fn register(&self, version: &AppVersion) -> Outcome {
        if version == self.own {
            return register::run(self, self.own, Order::THIS_BUILD);
        }
        let setup = files::program(self, version, file::SETUP);
        if self.kind(&setup)? != Kind::File {
            return Err(Problem::Damaged(setup));
        }
        programs::register(&setup, version)
    }

    fn holders(&self, path: &Path) -> Vec<String> {
        holders::of(path)
    }

    fn set_up_service(&self, program: &Path) -> Result<()> {
        service::set_up(program)
    }

    fn service_program(&self) -> Result<Option<PathBuf>> {
        service::program()
    }

    fn stop_service(&self) -> Result<()> {
        service::stop(self.install())
    }

    fn ask_service(&self, version: &AppVersion) -> Outcome {
        service::hello(version)
    }

    fn delete_service(&self) -> Result<()> {
        service::delete()
    }

    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()> {
        replace::register_tasks(&self.lock, launchers)
    }

    fn remove_tasks(&self) -> Result<()> {
        replace::remove_tasks(&self.lock)
    }

    fn check_launcher(&self) -> Result<()> {
        replace::check_launcher(&self.lock)
    }

    fn turn_replacement_off(&self) -> Outcome {
        self.opens.replace(Some(replace::off(&self.lock)?));
        Ok(())
    }

    fn undo_unfinished_replacement(&self) -> Outcome {
        if let Some(now) = replace::undo_unfinished(&self.lock)? {
            self.opens.replace(Some(now));
        }
        Ok(())
    }

    fn write_shortcut(&self) -> Result<()> {
        shortcut::write(&shortcut_path()?, &self.install().launcher(), &[arg::OPEN])
    }

    fn remove_shortcut(&self) -> Result<()> {
        disk::remove(&shortcut_path()?)
    }

    fn app(&self) -> Result<App> {
        let image = match app::running()? {
            Running::Nobody => return Ok(App::Nobody),
            Running::Unreachable => return Ok(App::Unreachable),
            Running::From(image) => image,
        };
        if let Some(version) = self.install().version_of(&image, &[file::APP]) {
            return Ok(App::Installed(version));
        }
        Ok(if is_per_user(&image) {
            App::PerUser
        } else {
            App::Portable
        })
    }

    fn app_status(&self) -> Option<AppStatus> {
        app::status(|image| self.install().version_of(image, &[file::APP]).is_some())
    }

    fn close_app(&self) -> Result<bool> {
        app::close(|image| self.install().version_of(image, &[file::APP]).is_some())
    }

    fn start_app(&self, version: &AppVersion) -> Outcome {
        app::start(&files::program(self, version, file::APP), &[]).map(drop)
    }

    fn prove_app(&self, version: &AppVersion, old: Option<&AppStatus>) -> Outcome {
        let is_new = |image: &Path| {
            let its = self.install().version_of(image, &[file::APP]);
            its.as_ref() == Some(version)
        };
        let program = files::program(self, version, file::APP);
        app::prove(&program, is_new, old).1
    }

    fn end_programs(&self, version: &AppVersion) -> Result<()> {
        programs::end_all(self.install(), version)
    }

    fn remove_user_data(&self, version: &AppVersion) -> bool {
        // It asks the user, and here there is nobody to answer.
        if self.is_silent() {
            return false;
        }
        let program = files::program(self, version, file::APP);
        let Ok(app) = app::start(&program, &[arg::UNINSTALL]) else {
            return false;
        };
        matches!(app.wait(None), Ok(true)) && matches!(app.exit_code(), Ok(Some(exit::OK)))
    }
}

fn shortcut_path() -> Result<PathBuf> {
    Ok(common_start_menu()?.join(format!("{PRODUCT}.lnk")))
}

/// Whether this is the app of a per-user copy. It may belong to another account than ours, so the
/// folder for the programs of the user is known only by its name.
fn is_per_user(image: &Path) -> bool {
    let Some(folder) = image.parent() else {
        return false;
    };
    let has_our_path = image.ends_with(Path::new(r"Programs\Tasklumen").join(file::APP));
    // A portable copy can be in any folder. If nobody knows which of them it is, the user is
    // asked to close it.
    has_our_path && matches!(is_portable(folder), Ok(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_portable_copy_is_not_closed_by_setup() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join(r"Programs\Tasklumen");
        fs::create_dir_all(&folder).unwrap();
        let app = folder.join(file::APP);
        assert!(is_per_user(&app));
        fs::write(folder.join(file::PORTABLE), "").unwrap();
        assert!(!is_per_user(&app));
        assert!(!is_per_user(&folder.join(file::CLI)));
        // The folder does not exist.
        assert!(!is_per_user(Path::new(
            r"C:\missing\Programs\Tasklumen\tasklumen.exe"
        )));
        assert!(!is_per_user(Path::new(r"C:\tools\tasklumen.exe")));
    }
}
