//! The launcher in a world of its own: a folder with a stand-in for the app, another one for
//! Windows Task Manager, and settings that nobody else reads.
#![cfg(windows)]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};
use tasklumen_ipc::ids::Nonce;
use tasklumen_ipc::instance::{AppReply, AppRequest, Surface};
use tasklumen_ipc::names::{arg, exit, file, object, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::instance::{Found, Running, claim_at, find_at};
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_ipc::win::shell::inbox::Inbox;
use tasklumen_ipc::win::shell::{self, Shell};
use tasklumen_ipc::win::testing::TestHive;
use tasklumen_launcher::entry::Entry;
use tasklumen_launcher::win::{Caller, World, run};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const VERSION: &str = "1.0.0";
/// Long enough on a busy PC.
const LONG: Duration = Duration::from_secs(60);
const SHORT: Duration = Duration::from_secs(1);
/// What the launcher returns if nothing has opened.
const FAILED: u32 = 1;

struct Pc {
    folder: tempfile::TempDir,
    machine: TestHive,
    settings: TestHive,
    /// Makes the names of this test its own.
    nonce: Nonce,
    said: Arc<Mutex<Vec<WinError>>>,
}

impl Pc {
    /// With Tasklumen installed, and nothing running.
    fn new() -> Self {
        let pc = Self {
            folder: tempfile::tempdir().unwrap(),
            machine: TestHive::new(),
            settings: TestHive::new(),
            nonce: random::nonce().unwrap(),
            said: Arc::default(),
        };
        let write = |name, value: &str| {
            let machine = &pc.machine;
            let value = Value::from_text(value);
            machine
                .create_key(registry::MACHINE, Lasting::Always)
                .unwrap();
            machine.write(registry::MACHINE, name, &value).unwrap();
        };
        write(
            registry::INSTALL_DIR,
            pc.install().folder().to_str().unwrap(),
        );
        write(registry::CURRENT_VERSION, VERSION);
        fs::create_dir_all(pc.app().parent().unwrap()).unwrap();
        fs::copy(stand_in(), pc.app()).unwrap();
        fs::copy(stand_in(), pc.task_manager()).unwrap();
        fs::write(pc.beside_the_app("stand-in-instance.txt"), pc.instance()).unwrap();
        pc
    }

    fn install(&self) -> Install {
        Install::at(self.folder.path().join("Tasklumen"))
    }

    fn app(&self) -> PathBuf {
        let version = AppVersion::new(VERSION).unwrap();
        self.install().version_folder(&version).join(file::APP)
    }

    fn beside_the_app(&self, name: &str) -> PathBuf {
        self.app().with_file_name(name)
    }

    /// Makes the app a bad one.
    fn flaw(&self, word: &str) {
        fs::write(self.beside_the_app("stand-in.txt"), word).unwrap();
    }

    fn task_manager(&self) -> PathBuf {
        self.folder.path().join(file::TASK_MANAGER)
    }

    fn instance(&self) -> String {
        format!(r"Local\Tasklumen.Test.{}", self.nonce)
    }

    fn marker(&self) -> String {
        format!(r"Local\Tasklumen.Test.{}.Marker", self.nonce)
    }

    fn world(&self, patience: Duration) -> World {
        let said = Arc::clone(&self.said);
        World {
            machine: self.machine.clone(),
            caller: Some(Caller {
                elevated: false,
                settings: self.settings.clone(),
            }),
            install: Ok(self.install()),
            // As the second launcher, which has nobody to wait for.
            inbox: Ok(Inbox::for_test(&self.task_manager(), &self.marker(), true)),
            instance: self.instance(),
            until: Instant::now() + patience,
            tell: Box::new(move |error| said.lock().unwrap().push(error)),
        }
    }

    fn run(&self, entry: Entry, patience: Duration) -> u32 {
        run(self.world(patience), entry)
    }

    /// The stand-in for Windows Task Manager has been started since the last question.
    fn task_manager_opened(&self) -> bool {
        let trace = self.folder.path().join("opened.txt");
        // It may have been created only just now.
        soon(|| trace.exists()) && fs::remove_file(&trace).is_ok()
    }

    fn nothing_opened(&self) -> bool {
        thread::sleep(Duration::from_millis(300));
        !self.folder.path().join("opened.txt").exists()
    }

    fn running(&self) -> Option<Running> {
        match find_at(&self.instance()).unwrap() {
            Found::Running(running) => Some(running),
            Found::Nobody => None,
            Found::Unreachable => panic!("nobody can talk to it"),
        }
    }

    fn surface(&self) -> Surface {
        let running = self.running().unwrap();
        match running.ask(&AppRequest::Status, LONG).unwrap() {
            AppReply::Status(status) => status.surface,
            other => panic!("{other:?}"),
        }
    }
}

impl Drop for Pc {
    /// Ends what is still running, so that the folder can go.
    fn drop(&mut self) {
        let _ = fs::remove_file(self.beside_the_app("stand-in.txt"));
        if let Ok(Found::Running(running)) = find_at(&self.instance())
            && running.info.process.pid != std::process::id()
        {
            let _ = running.close(LONG);
        }
        soon(|| fs::remove_dir_all(self.folder.path()).is_ok());
    }
}

/// Cargo puts the examples beside the programs.
fn stand_in() -> PathBuf {
    let programs = Path::new(env!("CARGO_BIN_EXE_tasklumen-launcher"));
    let file = programs.with_file_name("examples").join("stand_in.exe");
    assert!(
        file.exists(),
        "run this first: cargo build -p tasklumen-launcher --example stand_in"
    );
    file
}

fn soon(mut happens: impl FnMut() -> bool) -> bool {
    let begin = Instant::now();
    loop {
        if happens() {
            return true;
        }
        if begin.elapsed() > Duration::from_secs(10) {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn tasklumen_opens_and_there_is_only_one() {
    let pc = Pc::new();
    assert_eq!(pc.run(Entry::Open, LONG), exit::OK);
    let first = pc.running().unwrap();
    assert_eq!(first.info.version.as_str(), VERSION);
    for entry in [Entry::Ifeo, Entry::Open, Entry::Tray] {
        assert_eq!(pc.run(entry, LONG), exit::OK);
        let now = pc.running().unwrap();
        assert_eq!(now.info.process, first.info.process);
    }
    assert!(pc.nothing_opened());

    // Windows ends it when the user signs out, or setup when it needs the files.
    assert!(first.close(LONG).unwrap());
    assert!(pc.running().is_none());
    assert_eq!(pc.run(Entry::Ifeo, LONG), exit::OK);
    assert_ne!(pc.running().unwrap().info.process, first.info.process);
}

#[test]
fn after_signing_in_there_is_only_the_icon() {
    let pc = Pc::new();
    assert_eq!(pc.run(Entry::Tray, SHORT), exit::OK);
    assert!(soon(|| pc.running().is_some()));
    assert_eq!(pc.surface(), Surface::Hidden);
    assert_eq!(pc.run(Entry::Ifeo, LONG), exit::OK);
    assert_eq!(pc.surface(), Surface::Visible);
    assert!(pc.nothing_opened());
}

/// Two of them at the same moment, such as after a double click.
#[test]
fn two_at_once_open_one_window() {
    let pc = Pc::new();
    thread::scope(|scope| {
        let both = [Entry::Ifeo, Entry::Open].map(|entry| {
            let world = pc.world(LONG);
            scope.spawn(move || run(world, entry))
        });
        for one in both {
            assert_eq!(one.join().unwrap(), exit::OK);
        }
    });
    assert!(pc.running().is_some());
    assert!(pc.nothing_opened());
}

#[test]
fn an_elevated_launcher_starts_it_as_the_user() {
    let pc = Pc::new();
    let world = World {
        caller: Some(Caller {
            elevated: true,
            settings: pc.settings.clone(),
        }),
        ..pc.world(LONG)
    };
    let code = run(world, Entry::Ifeo);
    // A disposable machine may have no shell.
    if matches!(shell::find(), Shell::Missing(_)) {
        assert_eq!(code, exit::OPENED_WINDOWS_TASK_MANAGER);
        assert!(pc.task_manager_opened());
    } else {
        assert_eq!(code, exit::OK);
        assert!(pc.running().is_some());
        assert!(pc.nothing_opened());
    }
}

#[test]
fn a_bad_app_leads_to_windows_task_manager() {
    let pc = Pc::new();
    let opens_the_other = |patience| {
        let begin = Instant::now();
        let code = pc.run(Entry::Ifeo, patience);
        assert_eq!(code, exit::OPENED_WINDOWS_TASK_MANAGER);
        assert!(pc.task_manager_opened());
        begin.elapsed()
    };
    pc.flaw("crash");
    assert!(opens_the_other(LONG) < LONG / 2);
    pc.flaw("hang");
    assert!(opens_the_other(SHORT) >= SHORT);

    // Not a program.
    let _ = fs::remove_file(pc.beside_the_app("stand-in.txt"));
    assert!(soon(|| fs::write(pc.app(), "x").is_ok()));
    assert!(opens_the_other(LONG) < LONG / 2);
    fs::remove_file(pc.app()).unwrap();
    assert!(opens_the_other(LONG) < LONG / 2);
    assert!(pc.said.lock().unwrap().is_empty());
}

#[test]
fn a_hanging_tasklumen_is_left_alone() {
    let pc = Pc::new();
    let version = AppVersion::new(VERSION).unwrap();
    let mut hanging = claim_at(&pc.instance(), &version).unwrap().unwrap();
    hanging
        .serve(|_| {
            thread::sleep(Duration::from_secs(20));
            None
        })
        .unwrap();
    // This process may be so young that the launcher has patience with it.
    thread::sleep(Duration::from_secs(5));
    let begin = Instant::now();
    let patience = Duration::from_secs(5);
    let code = pc.run(Entry::Ifeo, patience);
    assert_eq!(code, exit::OPENED_WINDOWS_TASK_MANAGER);
    assert!(begin.elapsed() < patience);
    assert!(pc.task_manager_opened());

    // Also while the launcher itself is stuck, here with the question.
    let begin = Instant::now();
    let code = pc.run(Entry::Open, Duration::from_millis(100));
    assert_eq!(code, exit::OPENED_WINDOWS_TASK_MANAGER);
    assert!(begin.elapsed() < Duration::from_secs(1));
    assert!(pc.task_manager_opened());

    assert_eq!(pc.run(Entry::Tray, SHORT), exit::OK);
    assert!(pc.nothing_opened());
}

/// Any program of the user could say that it is Tasklumen and that its window is there.
#[test]
fn a_stranger_that_says_it_has_shown_itself_is_not_believed() {
    let pc = Pc::new();
    let version = AppVersion::new(VERSION).unwrap();
    let mut stranger = claim_at(&pc.instance(), &version).unwrap().unwrap();
    stranger
        .serve(|request| match request {
            AppRequest::Show { .. } => Some(AppReply::Shown),
            _ => None,
        })
        .unwrap();
    let code = pc.run(Entry::Ifeo, LONG);
    assert_eq!(code, exit::OPENED_WINDOWS_TASK_MANAGER);
    assert!(pc.task_manager_opened());
}

#[test]
fn signing_in_never_opens_windows_task_manager() {
    let pc = Pc::new();
    pc.flaw("crash");
    // Nobody waits for it, so nobody knows how it ends.
    assert_eq!(pc.run(Entry::Tray, SHORT), exit::OK);
    soon(|| fs::remove_file(pc.app()).is_ok());
    assert_eq!(pc.run(Entry::Tray, SHORT), FAILED);
    assert!(pc.nothing_opened());
    assert!(pc.said.lock().unwrap().is_empty());
}

#[test]
fn some_want_windows_task_manager() {
    let pc = Pc::new();
    assert_eq!(pc.run(Entry::Inbox, SHORT), exit::OK);
    assert!(pc.task_manager_opened());

    let opens_the_other = || {
        let code = pc.run(Entry::Ifeo, LONG);
        code == exit::OPENED_WINDOWS_TASK_MANAGER && pc.task_manager_opened()
    };
    let marker = Event::create(&pc.marker()).unwrap().event;
    assert!(opens_the_other());
    // The first launcher hears that the second one has done it.
    assert!(marker.wait(Duration::ZERO).unwrap());
    drop(marker);

    let key = registry::POLICIES;
    let name = registry::DISABLE_TASK_MANAGER;
    let forbidden = Value::from_number(1);
    pc.settings.create_key(key, Lasting::Always).unwrap();
    pc.settings.write(key, name, &forbidden).unwrap();
    assert!(opens_the_other());
    assert!(pc.running().is_none());
    // The start menu is not Ctrl+Shift+Esc.
    assert_eq!(pc.run(Entry::Open, LONG), exit::OK);
    assert!(pc.running().is_some());
}

#[test]
fn the_user_hears_about_it_if_nothing_opens() {
    let pc = Pc::new();
    fs::remove_file(pc.app()).unwrap();
    fs::remove_file(pc.task_manager()).unwrap();
    assert_eq!(pc.run(Entry::Tray, SHORT), FAILED);
    assert!(pc.said.lock().unwrap().is_empty());
    for entry in [Entry::Ifeo, Entry::Open, Entry::Inbox] {
        assert_eq!(pc.run(entry, SHORT), FAILED);
        let said: Vec<WinError> = pc.said.lock().unwrap().drain(..).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].code, 2, "{said:?}");
    }
}

#[test]
fn a_test_says_what_would_open() {
    let pc = Pc::new();
    let nonce = random::nonce().unwrap();
    let entry = Entry::SelfTest(nonce);
    assert_eq!(pc.run(entry, SHORT), FAILED, "nobody has asked");
    let asked = Event::create(&object::self_test(nonce)).unwrap().event;
    let answer = || {
        let code = pc.run(entry, SHORT);
        let said = asked.wait(Duration::ZERO).unwrap();
        asked.reset().unwrap();
        assert_eq!(code == exit::OK, said);
        said
    };
    assert!(answer());
    // Whoever tests may be opening Windows Task Manager at the same time.
    let marker = Event::create(&pc.marker()).unwrap().event;
    assert!(answer());
    drop(marker);
    fs::remove_file(pc.app()).unwrap();
    assert!(!answer());
    assert!(pc.nothing_opened());
    assert!(pc.running().is_none());
}

fn launcher(program: &Path) -> Command {
    let mut launcher = Command::new(program);
    launcher.creation_flags(CREATE_NO_WINDOW.0);
    launcher
}

/// Windows starts the launcher with whatever somebody has typed, and with his environment.
#[test]
fn the_command_line_of_a_stranger_starts_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let evil = folder.path().join(file::TASK_MANAGER);
    fs::copy(stand_in(), &evil).unwrap();
    let nonce = random::nonce().unwrap();
    let asked = Event::create(&object::self_test(nonce)).unwrap().event;
    // The last word makes sure that nothing opens on this PC either.
    let end = launcher(Path::new(env!("CARGO_BIN_EXE_tasklumen-launcher")))
        .arg(arg::IFEO)
        .arg(&evil)
        .arg("x".repeat(30_000))
        .arg(format!("{}{nonce}", arg::SELF_TEST))
        .current_dir(folder.path())
        .env("SystemRoot", folder.path())
        .env("ProgramFiles", folder.path())
        .env("PATH", folder.path())
        .status()
        .unwrap();
    // It depends on this PC what the answer is.
    assert_eq!(end.success(), asked.wait(Duration::ZERO).unwrap());
    assert!(!folder.path().join("opened.txt").exists());
}

#[test]
fn no_library_comes_from_the_folder_of_the_program() {
    let folder = tempfile::tempdir().unwrap();
    let copy = folder.path().join(file::LAUNCHER);
    fs::copy(env!("CARGO_BIN_EXE_tasklumen-launcher"), &copy).unwrap();
    // Windows would end the program if it tried to load one of them.
    for name in [
        "advapi32",
        "bcrypt",
        "bcryptprimitives",
        "combase",
        "gdi32",
        "kernelbase",
        "msvcp140",
        "ntdll",
        "ole32",
        "oleaut32",
        "shcore",
        "shell32",
        "user32",
        "userenv",
        "vcruntime140",
        "version",
        "ws2_32",
        "wtsapi32",
    ] {
        fs::write(folder.path().join(name).with_extension("dll"), "x").unwrap();
    }
    let end = launcher(&copy)
        .arg(arg::SELF_CHECK)
        .current_dir(folder.path())
        .status()
        .unwrap();
    assert_eq!(end.code(), Some(0));
}
