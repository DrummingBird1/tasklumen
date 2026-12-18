use super::*;
use crate::fake::{Package, version};
use std::collections::BTreeMap;
use tasklumen_ipc::names::exit;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::testing::FakeRegistry;
use tasklumen_update::win::proof::NotProven;
use tempfile::TempDir;
use windows::Win32::Foundation::ERROR_DISK_FULL;

const OLD: &str = "1.4.0";
const NEW: &str = "1.5.0";

/// The files are real ones in a folder of the test. Everything else is here.
struct Pc {
    folder: TempDir,
    user: FakeRegistry,
    runs: RefCell<Running>,
    shortcut: RefCell<Option<PathBuf>>,
    has_start_menu: Cell<bool>,
    app_stays: Cell<bool>,
    silent: Cell<bool>,
    answer: Cell<bool>,
    asked: Cell<u32>,
    starts: Cell<u32>,
}

impl Pc {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            user: FakeRegistry::new(),
            runs: RefCell::new(Running::Nobody),
            shortcut: RefCell::default(),
            has_start_menu: Cell::new(true),
            app_stays: Cell::new(false),
            silent: Cell::new(false),
            answer: Cell::new(false),
            asked: Cell::new(0),
            starts: Cell::new(0),
        }
    }

    /// This version is installed, and its app is running.
    fn with(text: &str) -> Self {
        let pc = Self::new();
        assert_eq!(pc.install(text, &Package::new(text)), Ok(Done::Installed));
        assert_eq!(pc.copy().start(), Ok(true));
        pc
    }

    fn copy(&self) -> PerUser<'_, Self, FakeRegistry> {
        PerUser {
            folder: self.folder.path().join("Programs").join("Tasklumen"),
            user: &self.user,
            desktop: self,
            ui: self,
        }
    }

    fn app(&self) -> PathBuf {
        self.copy().app()
    }

    fn install(&self, text: &str, package: &Package) -> std::result::Result<Done, Failed> {
        self.copy()
            .run(&version(text), &package.files(), Some(false))
    }

    /// Everything that a user could find afterwards. The paths begin in the folder of this test.
    fn everything(&self) -> BTreeMap<String, String> {
        let folder = self.folder.path().display().to_string();
        let mut all = BTreeMap::new();
        if let Ok(files) = fs::read_dir(self.copy().folder) {
            for file in files.map(|file| file.unwrap()) {
                let name = file.file_name().into_string().unwrap();
                all.insert(name, fs::read_to_string(file.path()).unwrap());
            }
        }
        for name in self.user.values(registry::UNINSTALL).unwrap() {
            let value = self.user.read(registry::UNINSTALL, &name).unwrap().unwrap();
            let text = value.as_text().unwrap_or_else(|| format!("{value:?}"));
            all.insert(name, text.replace(&folder, ""));
        }
        if let Some(app) = &*self.shortcut.borrow() {
            let app = app.display().to_string();
            all.insert("the shortcut".to_owned(), app.replace(&folder, ""));
        }
        all
    }

    fn runs_our_app(&self) -> bool {
        *self.runs.borrow() == Running::From(self.app())
    }
}

impl Desktop for Pc {
    fn running(&self) -> Result<Running> {
        Ok(self.runs.borrow().clone())
    }

    fn status(&self, _: &Path) -> Option<AppStatus> {
        None
    }

    fn close(&self, _: &Path) -> Result<bool> {
        if !self.app_stays.get() {
            self.runs.replace(Running::Nobody);
        }
        Ok(!self.app_stays.get())
    }

    fn start(&self, app: &Path) -> Outcome {
        assert_eq!(*self.runs.borrow(), Running::Nobody);
        self.runs.replace(Running::From(app.to_owned()));
        self.starts.set(self.starts.get() + 1);
        Ok(())
    }

    fn prove(&self, app: &Path, _: Option<&AppStatus>) -> std::result::Result<(), Failed> {
        if fs::read_to_string(app).unwrap().contains("blind") {
            return Err(Problem::NotProven(NotProven::NoData).into());
        }
        Ok(self.start(app)?)
    }

    fn write_shortcut(&self, app: &Path) -> Result<()> {
        if !self.has_start_menu.get() {
            return Err(WinError::new("the error of the test", ERROR_DISK_FULL));
        }
        self.shortcut.replace(Some(app.to_owned()));
        Ok(())
    }

    fn remove_shortcut(&self) -> Result<()> {
        self.shortcut.replace(None);
        Ok(())
    }
}

impl Ui for Pc {
    fn is_silent(&self) -> bool {
        self.silent.get()
    }

    fn doing(&self, _: Doing) {}

    fn ask(&self, question: Question) -> bool {
        self.asked.set(self.asked.get() + 1);
        assert!(self.asked.get() < 50, "setup asks for ever");
        let answer = self.answer.get() && !self.silent.get();
        if answer && question == Question::OtherCopy {
            // The user has closed it himself.
            self.runs.replace(Running::Nobody);
        }
        answer
    }
}

#[test]
fn a_new_copy_has_what_one_user_needs() {
    let pc = Pc::with(OLD);
    let all = pc.everything();
    let files: Vec<_> = all.keys().filter(|name| name.ends_with(".exe")).collect();
    assert_eq!(files, [file::APP, file::CLI]);
    let names = |text: &str| all.keys().filter(|name| name.contains(text)).count();
    assert_eq!((names(".old"), names(".new"), names("exchange")), (0, 0, 0));
    assert_eq!(*pc.shortcut.borrow(), Some(pc.app()));
    let text = |name| pc.user.text(registry::UNINSTALL, name).unwrap().unwrap();
    assert_eq!(text("DisplayVersion"), OLD);
    assert!(text("UninstallString").ends_with(r#"\tasklumen.exe" --uninstall"#));
    assert_eq!(
        pc.user.number(registry::UNINSTALL, "UpdateCheck"),
        Ok(Some(0))
    );
    assert!(pc.runs_our_app());

    // Scripts and winget do not want a window.
    let pc = Pc::new();
    pc.silent.set(true);
    pc.install(OLD, &Package::new(OLD)).unwrap();
    assert_eq!(pc.copy().start(), Ok(false));
    assert_eq!(pc.starts.get(), 0);
}

#[test]
fn a_first_install_that_fails_leaves_nothing() {
    let pc = Pc::new();
    pc.has_start_menu.set(false);
    let failed = pc.install(OLD, &Package::new(OLD)).unwrap_err();
    assert!(
        matches!(failed, Failed::Undone(Problem::Windows(_))),
        "{failed}"
    );
    assert_eq!(pc.everything(), BTreeMap::new());
    assert!(!pc.copy().folder.exists());
}

#[test]
fn a_new_version_takes_the_place_of_the_old_one() {
    for (was_running, silent) in [(true, false), (true, true), (false, false), (false, true)] {
        let pc = Pc::with(OLD);
        if !was_running {
            pc.close(Path::new("")).unwrap();
        }
        pc.silent.set(silent);
        assert_eq!(pc.install(NEW, &Package::new(NEW)), Ok(Done::Changed));
        assert_eq!(pc.everything(), Pc::with(NEW).everything());
        // In silent mode the window is there only if it was there before.
        assert_eq!(pc.runs_our_app(), was_running || !silent);
        assert_eq!(pc.asked.get(), 0);
    }
}

#[test]
fn a_new_version_that_does_not_work_is_undone() {
    let pc = Pc::with(OLD);
    let before = pc.everything();
    let starts = pc.starts.get();
    let blind = Package::new(NEW).with_fault(file::APP, "blind");
    let failed = pc.install(NEW, &blind);
    assert_eq!(failed, Err(Problem::NotProven(NotProven::NoData).into()));
    assert_eq!(pc.everything(), before);
    assert!(pc.runs_our_app() && pc.starts.get() == starts + 1);

    // Nobody starts an app that was not running.
    pc.close(Path::new("")).unwrap();
    pc.install(NEW, &blind).unwrap_err();
    assert_eq!(*pc.runs.borrow(), Running::Nobody);
}

#[test]
fn an_app_that_does_not_close_is_not_killed() {
    let pc = Pc::with(OLD);
    let before = pc.everything();
    pc.app_stays.set(true);
    let failed = pc.install(NEW, &Package::new(NEW));
    assert_eq!(failed, Err(Problem::AppStays.into()));
    assert_eq!(pc.everything(), before);
    assert!(pc.runs_our_app());
}

#[test]
fn only_the_user_closes_another_copy() {
    let portable = Running::From(r"C:\tools\tasklumen.exe".into());
    for other in [portable, Running::Unreachable] {
        let pc = Pc::with(OLD);
        let before = pc.everything();
        pc.runs.replace(other.clone());
        pc.silent.set(true);
        let failed = pc.install(NEW, &Package::new(NEW)).unwrap_err();
        assert_eq!(failed, Failed::Undone(Problem::OtherCopy));
        assert_eq!(failed.problem().exit_code(), exit::IN_USE);
        assert_eq!(pc.everything(), before);
        assert_eq!(*pc.runs.borrow(), other);

        pc.silent.set(false);
        pc.answer.set(true);
        assert_eq!(pc.install(NEW, &Package::new(NEW)), Ok(Done::Changed));
        assert!(pc.runs_our_app());

        // A first install does not need the other one to be gone.
        let pc = Pc::new();
        pc.runs.replace(other.clone());
        assert_eq!(pc.install(NEW, &Package::new(NEW)), Ok(Done::Installed));
        assert_eq!(pc.copy().start(), Ok(false));
        assert_eq!(*pc.runs.borrow(), other);
    }
}

#[test]
fn nothing_closes_if_every_file_is_right() {
    let pc = Pc::with(OLD);
    let before = pc.everything();
    pc.user
        .delete(registry::UNINSTALL, "DisplayVersion")
        .unwrap();
    pc.remove_shortcut().unwrap();
    pc.app_stays.set(true);
    assert_eq!(pc.install(OLD, &Package::new(OLD)), Ok(Done::Same));
    assert_eq!(pc.everything(), before);
}

#[test]
fn a_damaged_file_is_replaced() {
    let pc = Pc::with(OLD);
    let before = pc.everything();
    fs::write(pc.copy().folder.join(file::CLI), "damaged").unwrap();
    assert_eq!(pc.install(OLD, &Package::new(OLD)), Ok(Done::Changed));
    assert_eq!(pc.everything(), before);
}

#[test]
fn an_older_version_needs_a_yes() {
    let pc = Pc::with(NEW);
    let before = pc.everything();
    let older = Err(Problem::Older(version(NEW)).into());
    assert_eq!(pc.install(OLD, &Package::new(OLD)), older);
    assert!(pc.runs_our_app() && pc.everything() == before);
    pc.answer.set(true);
    assert_eq!(pc.install(OLD, &Package::new(OLD)), Ok(Done::Changed));
    assert_eq!(pc.everything(), Pc::with(OLD).everything());
}

#[test]
fn a_portable_copy_in_this_folder_stays_as_it_is() {
    let pc = Pc::new();
    let folder = pc.copy().folder;
    fs::create_dir_all(&folder).unwrap();
    let marker = folder.join(file::PORTABLE);
    for path in [&marker, &pc.app()] {
        fs::write(path, "of the user").unwrap();
    }
    let before = pc.everything();
    let failed = pc.install(NEW, &Package::new(NEW));
    assert_eq!(failed, Err(Problem::NotOurs(marker).into()));
    assert_eq!(pc.everything(), before);
}

#[test]
fn an_interrupted_exchange_is_no_obstacle() {
    const LATER: &str = "1.6.0";
    let pc = Pc::with(OLD);
    pc.close(Path::new("")).unwrap();
    let folder = pc.copy().folder;
    let new = Package::new(NEW);
    let mut files = new.files();
    files.retain(|file| !NOT_NEEDED.contains(&file.name));
    drop(Exchange::new(&folder, &files).unwrap());
    // The power went between the two new names of the app.
    fs::rename(pc.app(), folder.join("tasklumen.exe.new")).unwrap();
    assert_eq!(pc.install(LATER, &Package::new(LATER)), Ok(Done::Changed));
    assert_eq!(pc.everything(), Pc::with(LATER).everything());
}
