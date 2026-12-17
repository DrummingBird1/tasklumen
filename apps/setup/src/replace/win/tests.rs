use super::*;
use crate::lock::Lock;
use crate::replace::{Now, OnError, off, on};
use std::fs;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tasklumen_ipc::names::{PRODUCT, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::file::sha256_of;
use tasklumen_ipc::win::registry::Lasting;
use tasklumen_ipc::win::replacement::{fingerprint, ours};
use tasklumen_ipc::win::testing;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::Security::DACL_SECURITY_INFORMATION;

/// An installation in a folder of the test. A program of Windows plays the launcher.
fn installation(launcher: &str) -> (tempfile::TempDir, Install) {
    let folder = tempfile::tempdir().unwrap();
    let install = Install::at(folder.path().join(PRODUCT));
    fs::create_dir(install.folder()).unwrap();
    let program = fs::read(system32().unwrap().join(launcher)).unwrap();
    fs::write(install.launcher(), program).unwrap();
    (folder, install)
}

#[test]
fn variables_of_one_user_do_not_count() {
    let windows = expand("%SystemRoot%").unwrap();
    assert!(Path::new(&windows).join("System32").is_dir());
    for text in [r"%LOCALAPPDATA%\x.exe", "%no such%", "a b", ""] {
        assert!(expand(text).unwrap() == text, "{text}");
    }
    // Windows gives the profile that is the model for new users.
    let of_this_user = std::env::var("USERPROFILE").unwrap();
    assert!(expand("%USERPROFILE%").unwrap() != of_this_user);
}

#[test]
fn the_program_that_windows_starts_is_recognised() {
    let (_folder, install) = installation("hostname.exe");
    let system32 = system32().unwrap();
    let look = |image: &Path| which(image.to_owned(), &install);
    assert_eq!(look(&install.launcher()), Ok(Started::Launcher));
    let also = install
        .folder()
        .join(r"..\TASKLUMEN\Tasklumen-Launcher.exe");
    assert_eq!(look(&also), Ok(Started::Launcher));
    let task_manager = system32.join("TASKMGR.EXE");
    assert_eq!(look(&task_manager), Ok(Started::TaskManager));
    // The same content in another file is another program.
    let same = system32.join("hostname.exe");
    assert_eq!(look(&same), Ok(Started::Other(same.clone())));
    fs::remove_file(install.launcher()).unwrap();
    let gone = install.launcher();
    assert_eq!(look(&gone), Ok(Started::Other(gone.clone())));
    assert_eq!(look(&task_manager), Ok(Started::TaskManager));
}

#[test]
fn a_launcher_that_cannot_run_is_noticed() {
    let check = |install: &Install| ThisPc::new(install).self_check(Who::Administrator);
    // This one returns 0, whatever it is asked to do.
    let (_folder, healthy) = installation("attrib.exe");
    assert_eq!(check(&healthy), Ok(()));
    let (_folder, broken) = installation("hostname.exe");
    assert!(check(&broken).unwrap_err().is(ERROR_INVALID_FUNCTION));
    fs::remove_file(broken.launcher()).unwrap();
    assert!(check(&broken).unwrap_err().is(ERROR_FILE_NOT_FOUND));

    let ping = system32().unwrap().join("ping.exe");
    let time = Duration::from_millis(300);
    let late = run(
        Who::Administrator,
        &ping,
        &["-n", "60", "127.0.0.1"],
        time,
        "ping",
    );
    assert_eq!(late, Err(WinError::new("ping", ERROR_TIMEOUT)));
}

/// In memory only. It registers nothing.
#[test]
fn windows_understands_both_tasks() {
    let scheduler = Scheduler::connect().unwrap();
    let launcher = Install::at(r"C:\Program Files\Tasklumen".into()).launcher();
    for task in tasks(&system32().unwrap(), &launcher, &[[0xa5; 32]; 2]).unwrap() {
        let written = as_windows_writes_it(&scheduler, &task.xml).unwrap();
        assert!(is_as_meant(&written, &task.xml), "{written}");
        let again = as_windows_writes_it(&scheduler, &written).unwrap();
        assert_eq!(again, written);

        let other = task.xml.replace("<Enabled>true", "<Enabled>false");
        let other = as_windows_writes_it(&scheduler, &other).unwrap();
        assert!(!is_as_meant(&other, &written), "{other}");
        let nonsense = task.xml.replace("SessionUnlock", "x").replace("PT1M", "x");
        assert!(as_windows_writes_it(&scheduler, &nonsense).is_err());
    }
}

/// For tests that change what the whole PC does. They must not disturb each other.
struct Machine<'a> {
    pc: ThisPc<'a>,
    _alone: MutexGuard<'static, ()>,
}

const OPTIONS: &str = registry::TASK_MANAGER_OPTIONS;

impl<'a> Machine<'a> {
    fn new(install: &'a Install) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        testing::only_on_a_disposable_machine();
        let machine = Self {
            _alone: ALONE.lock().unwrap_or_else(PoisonError::into_inner),
            pc: ThisPc::new(install),
        };
        machine.set(None);
        machine
    }

    /// As setup leaves it, with this program as the app. Turning it on also needs somebody who is
    /// signed in and sees a desktop.
    fn install(&self, app: &Path) {
        let shell = shell::find();
        assert!(!matches!(shell, Shell::Missing(_)), "no desktop: {shell:?}");
        let version = AppVersion::new("1.0.0").unwrap();
        let folder = self.pc.install.version_folder(&version);
        fs::create_dir_all(&folder).unwrap();
        fs::copy(app, folder.join(file::APP)).unwrap();
        let folder = self.pc.install.folder().to_str().unwrap();
        let [machine, _] = self.pc.views();
        let key = registry::MACHINE;
        machine.create_key(key, Lasting::Always).unwrap();
        for (name, value) in [
            (registry::INSTALL_DIR, folder),
            (registry::CURRENT_VERSION, version.as_str()),
        ] {
            machine.write(key, name, &Value::from_text(value)).unwrap();
        }
    }

    fn set(&self, value: Option<&Value>) {
        let [machine, _] = self.pc.views();
        if let Some(value) = value {
            machine.create_key(OPTIONS, Lasting::Always).unwrap();
            machine.write(OPTIONS, registry::DEBUGGER, value).unwrap();
        } else {
            machine.delete(OPTIONS, registry::DEBUGGER).unwrap();
        }
    }

    /// What 64-bit and 32-bit programs see.
    fn value(&self) -> Option<Value> {
        let views = self.pc.views();
        let [a, b] = views.map(|view| view.read(OPTIONS, registry::DEBUGGER).unwrap());
        assert_eq!(a, b);
        a
    }

    fn state(&self) -> Option<u32> {
        let [machine, _] = self.pc.views();
        let state = machine.number(registry::REPLACEMENT, registry::STATE);
        state.unwrap()
    }
}

impl Drop for Machine<'_> {
    fn drop(&mut self) {
        let [machine, _] = self.pc.views();
        let _ = machine.delete(OPTIONS, registry::DEBUGGER);
        let _ = self.pc.remove_tasks();
        for key in [registry::REPLACEMENT, registry::MACHINE] {
            for name in machine.values(key).unwrap_or_default() {
                let _ = machine.delete(key, &name);
            }
            let _ = machine.delete_empty_key(key);
        }
    }
}

/// A tool that opens, does nothing and ends.
fn tool() -> Value {
    let cmd = system32().unwrap().join("cmd.exe");
    Value::from_text(&format!("\"{}\" /c exit", cmd.display()))
}

#[test]
#[ignore = "changes the PC"]
fn machine_windows_starts_what_the_registry_says() {
    testing::only_on_a_disposable_machine();
    let (_folder, install) = installation("attrib.exe");
    let machine = Machine::new(&install);
    assert_eq!(machine.pc.what_starts(), Ok(Started::TaskManager));
    machine.set(Some(&ours(&install)));
    assert_eq!(machine.pc.what_starts(), Ok(Started::Launcher));
    machine.set(Some(&tool()));
    let found = machine.pc.what_starts().unwrap();
    let Started::Other(found) = found else {
        panic!("{found:?}");
    };
    let cmd = system32().unwrap().join("cmd.exe");
    assert_eq!(FileId::of_path(&found), FileId::of_path(&cmd));
    assert!(!machine.pc.is_gone(&tool()));
    let missing = Value::from_text(r"C:\no such folder\x.exe");
    machine.set(Some(&missing));
    assert!(machine.pc.what_starts().is_err());
    assert!(machine.pc.is_gone(&missing));
}

/// An access list as text, such as `D:P(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)`: only SYSTEM and the
/// administrators may change the thing, and users may read and run it.
fn assert_users_cannot_change(access: &windows::core::Result<BSTR>) {
    const RUN: &str = "0x1200a9";
    let access = text(access.as_ref().unwrap());
    let mut can_run = false;
    for entry in access.split('(').skip(1) {
        let parts: Vec<&str> = entry.trim_end_matches(')').split(';').collect();
        let [kind, _, rights, _, _, who] = parts[..] else {
            panic!("{access}");
        };
        let may_change = ["SY", "BA"].contains(&who);
        let may_only_look = [RUN, "FR"].contains(&rights);
        assert!(kind == "A" && (may_change || may_only_look), "{access}");
        can_run |= (rights, who) == (RUN, "BU");
    }
    assert!(can_run, "{access}");
}

#[test]
#[ignore = "changes the PC"]
fn machine_the_guard_works_as_system() {
    testing::only_on_a_disposable_machine();
    let (_folder, install) = installation("attrib.exe");
    let machine = Machine::new(&install);
    let pc = &machine.pc;
    assert_eq!(pc.remove_tasks(), Ok(()));
    let scheduler = Scheduler::connect().unwrap();
    let hash = sha256_of(&fs::read(install.launcher()).unwrap()).unwrap();

    // Somebody was faster than setup. He keeps every right for himself.
    let everything = VARIANT::from("D:P(A;OICI;FA;;;WD)");
    let [_, other] = tasks(&system32().unwrap(), &install.launcher(), &[hash]).unwrap();
    // SAFETY: everything here belongs to a service that is connected, and there is no password.
    unsafe {
        let root = scheduler.folder("\\").unwrap().unwrap();
        let name = BSTR::from(name_of_our_folder());
        let folder = root.CreateFolder(&name, &everything).unwrap();
        for name in [task::GUARD, "Other"] {
            folder
                .RegisterTask(
                    &BSTR::from(name),
                    &BSTR::from(&other.xml),
                    TASK_CREATE_OR_UPDATE.0,
                    &VARIANT::from(other.account.sid()),
                    &VARIANT::default(),
                    TASK_LOGON_GROUP,
                    &everything,
                )
                .unwrap();
        }
    }
    pc.register_tasks(&[hash]).unwrap();
    assert!(scheduler.task("Other").unwrap().is_none());
    let assert_is_safe = || {
        let dacl = DACL_SECURITY_INFORMATION.0.cast_signed();
        let folder = scheduler.folder(task::FOLDER).unwrap().unwrap();
        // SAFETY: the folder belongs to a service that is connected.
        assert_users_cannot_change(&unsafe { folder.GetSecurityDescriptor(dacl) });
        for name in [task::GUARD, task::CHECK] {
            let task = scheduler.task(name).unwrap().unwrap();
            // SAFETY: the task belongs to a service that is connected.
            assert_users_cannot_change(&unsafe { task.GetSecurityDescriptor(dacl) });
        }
    };
    assert_is_safe();

    machine.set(Some(&ours(&install)));
    assert_eq!(pc.run_guard(), Ok(()));
    assert_eq!(machine.value(), Some(ours(&install)));
    // An upgrade registers them again, and an old version may have left something.
    let folder = scheduler.folder(task::FOLDER).unwrap().unwrap();
    // SAFETY: the folder belongs to a service that is connected.
    unsafe { folder.CreateFolder(&BSTR::from("Old"), &VARIANT::default()) }.unwrap();
    pc.register_tasks(&[[7; 32], hash]).unwrap();
    assert!(scheduler.folder(r"\Tasklumen\Old").unwrap().is_none());
    assert_is_safe();
    assert_eq!(pc.run_guard(), Ok(()));
    assert_eq!(machine.value(), Some(ours(&install)));

    fs::write(install.launcher(), "changed").unwrap();
    assert!(pc.run_guard().is_err());
    assert_eq!(machine.value(), None);

    pc.remove_tasks().unwrap();
    assert!(scheduler.folder(task::FOLDER).unwrap().is_none());
    assert_eq!(pc.remove_tasks(), Ok(()));
    assert!(pc.run_guard().unwrap_err().is(ERROR_FILE_NOT_FOUND));
}

/// The launcher here is none, so the live test must fail.
#[test]
#[ignore = "changes the PC"]
fn machine_a_launcher_that_does_not_answer_is_undone() {
    testing::only_on_a_disposable_machine();
    let (_folder, install) = installation("attrib.exe");
    let machine = Machine::new(&install);
    machine.install(&install.launcher());
    let lock = Lock::for_test(install.folder());
    for before in [None, Some(tool())] {
        machine.set(before.as_ref());
        let agreed = before.as_ref().map(|tool| fingerprint(tool).unwrap());
        let result = on(&lock, agreed);
        assert!(matches!(result, Err(OnError::Undone(_))), "{result:?}");
        assert_eq!(machine.value(), before);
        // It has come far enough to begin.
        assert_eq!(machine.state(), Some(0));
        let scheduler = Scheduler::connect().unwrap();
        assert!(scheduler.folder(task::FOLDER).unwrap().is_none());
    }
    assert_eq!(off(&lock), Ok(Now::OtherTool(tool())));
}

/// With the real launcher in its real place. A stand-in plays the app.
///
/// Run this first: `cargo build -p tasklumen-launcher --bins --examples`.
#[test]
#[ignore = "changes the PC"]
fn machine_windows_opens_tasklumen_until_it_is_turned_off() {
    testing::only_on_a_disposable_machine();
    let built = std::env::current_exe().unwrap();
    let mut folders = built.ancestors();
    let built = folders.find(|folder| folder.join(file::LAUNCHER).exists());
    let built = built.expect("the launcher is not built");
    let install = Install::of_this_pc().unwrap();
    assert!(!install.folder().exists(), "Tasklumen is installed here");
    let machine = Machine::new(&install);
    machine.install(&built.join(r"examples\stand_in.exe"));
    fs::copy(built.join(file::LAUNCHER), install.launcher()).unwrap();
    let lock = Lock::for_test(install.folder());

    for before in [None, Some(tool())] {
        machine.set(before.as_ref());
        let agreed = before.as_ref().map(|tool| fingerprint(tool).unwrap());
        assert_eq!(on(&lock, agreed), Ok(()));
        assert_eq!(machine.state(), Some(2));
        assert_eq!(machine.value(), Some(ours(&install)));
        assert_eq!(machine.pc.what_starts(), Ok(Started::Launcher));

        // A 32-bit program gets it too.
        let nonce = random::nonce().unwrap();
        let answer = Event::create(&object::self_test(nonce)).unwrap().event;
        let windows = system32().unwrap().with_file_name("SysWOW64");
        let end = Command::new(windows.join("cmd.exe"))
            .args(["/c", "taskmgr", &format!("{}{nonce}", arg::SELF_TEST)])
            .status()
            .unwrap();
        assert!(end.success());
        assert_eq!(answer.wait(LIVE_TEST), Ok(true));

        let expected = before.clone().map_or(Now::TaskManager, Now::Previous);
        assert_eq!(off(&lock), Ok(expected));
        assert_eq!(machine.state(), Some(0));
        assert_eq!(machine.value(), before);
        let scheduler = Scheduler::connect().unwrap();
        assert!(scheduler.folder(task::FOLDER).unwrap().is_none());
    }
    machine.set(None);
    assert_eq!(machine.pc.what_starts(), Ok(Started::TaskManager));
    // Windows may need a moment to let go of a program that has ended.
    let start = clock::now();
    while fs::remove_dir_all(install.folder()).is_err() {
        assert!(clock::now().since(start) < LIVE_TEST);
        thread::sleep(Duration::from_millis(50));
    }
}
