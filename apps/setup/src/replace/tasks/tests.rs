use super::*;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::file::sha256_of;
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_ipc::win::replacement::ours;
use tasklumen_ipc::win::testing::TestHive;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// An installation in a folder of its own. The keys are below those of the user.
struct Pc {
    hive: TestHive,
    folder: tempfile::TempDir,
}

const OPTIONS: &str = "Options";
const RULES: &str = "Rules";

impl Pc {
    /// `launcher`: a program of Windows that plays it.
    fn new(launcher: &str) -> Self {
        let pc = Self {
            hive: TestHive::new(),
            folder: tempfile::tempdir().unwrap(),
        };
        let launcher = fs::read(system32().unwrap().join(launcher)).unwrap();
        fs::create_dir(pc.install().folder()).unwrap();
        fs::write(pc.launcher(), launcher).unwrap();
        pc.hive.create_key(OPTIONS, Lasting::Always).unwrap();
        pc.set(&ours(&pc.install()));
        pc
    }

    /// It ends with 0, whatever one asks it to do.
    fn healthy() -> Self {
        Self::new("attrib.exe")
    }

    fn install(&self) -> Install {
        Install::at(self.folder.path().join(PRODUCT))
    }

    fn launcher(&self) -> PathBuf {
        self.install().launcher()
    }

    fn hash(&self) -> [u8; 32] {
        sha256_of(&fs::read(self.launcher()).unwrap()).unwrap()
    }

    fn set(&self, value: &Value) {
        self.hive.write(OPTIONS, registry::DEBUGGER, value).unwrap();
    }

    fn value(&self) -> Option<Value> {
        self.hive.read(OPTIONS, registry::DEBUGGER).unwrap()
    }

    /// Whether our value is still there after the guard has run, and what the guard returns.
    fn guard(&self, hashes: &[[u8; 32]]) -> (bool, Option<i32>) {
        let (system32, launcher) = (system32().unwrap(), self.launcher());
        let places = Places {
            system32: usual(&system32).unwrap(),
            launcher: usual(&launcher).unwrap(),
            options: &format!(r"HKCU\{}{OPTIONS}", self.hive.path()),
            rules: &format!(r"HKCU\{}{RULES}", self.hive.path()),
        };
        let end = Command::new(system32.join("cmd.exe"))
            .raw_arg(command(&places, hashes))
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (self.value().is_some(), end.status.code())
    }

    fn hold(&self) -> File {
        let mut file = OpenOptions::new();
        file.read(true).share_mode(0).open(self.launcher()).unwrap()
    }
}

const STAYS: (bool, Option<i32>) = (true, Some(0));
const OTHER_HASH: [u8; 32] = [0xa5; 32];

#[test]
fn the_guard_leaves_a_healthy_launcher_alone() {
    let pc = Pc::healthy();
    let hash = pc.hash();
    assert_eq!(pc.guard(&[hash]), STAYS);
    // While the launcher is exchanged.
    assert_eq!(pc.guard(&[hash, OTHER_HASH]), STAYS);
    assert_eq!(pc.guard(&[OTHER_HASH, hash]), STAYS);
    // A key without rules.
    pc.hive.create_key(RULES, Lasting::Always).unwrap();
    assert_eq!(pc.guard(&[hash]), STAYS);
}

#[test]
fn a_launcher_that_somebody_reads_is_healthy() {
    let pc = Pc::healthy();
    let hash = pc.hash();
    let file = pc.hold();
    thread::scope(|scope| {
        scope.spawn(move || {
            thread::sleep(Duration::from_secs(2));
            drop(file);
        });
        assert_eq!(pc.guard(&[hash]), STAYS);
    });
}

#[test]
fn the_guard_removes_our_value_if_the_launcher_cannot_run() {
    /// Breaks something, and may hold it until the guard has ended.
    type Break = fn(&Pc) -> Option<File>;
    let cases: [(&str, &str, Break); 7] = [
        ("missing", "attrib.exe", |pc| {
            fs::remove_file(pc.launcher()).unwrap();
            None
        }),
        ("no folder", "attrib.exe", |pc| {
            fs::remove_dir_all(pc.install().folder()).unwrap();
            None
        }),
        ("empty", "attrib.exe", |pc| {
            fs::write(pc.launcher(), "").unwrap();
            None
        }),
        ("changed", "attrib.exe", |pc| {
            fs::copy(system32().unwrap().join("help.exe"), pc.launcher()).unwrap();
            None
        }),
        ("held", "attrib.exe", |pc| Some(pc.hold())),
        ("rules", "attrib.exe", |pc| {
            let rule = format!(r"{RULES}\a9e18c21");
            pc.hive.create_key(&rule, Lasting::Always).unwrap();
            None
        }),
        ("returns an error", "hostname.exe", |_| None),
    ];
    thread::scope(|scope| {
        for (what, launcher, break_it) in cases {
            scope.spawn(move || {
                let pc = Pc::new(launcher);
                let hash = pc.hash();
                let held = break_it(&pc);
                assert!(!pc.guard(&[hash]).0, "{what}");
                drop(held);
            });
        }
    });
}

#[test]
fn a_file_that_is_no_program_does_not_count_as_a_launcher() {
    let pc = Pc::healthy();
    fs::write(pc.launcher(), "this is a text").unwrap();
    assert!(!pc.guard(&[pc.hash()]).0);
}

#[test]
fn the_guard_never_touches_the_value_of_another_tool() {
    let pc = Pc::healthy();
    fs::remove_file(pc.launcher()).unwrap();
    let others = [
        Value::from_text(r"C:\tools\procexp64.exe"),
        Value::from_text(r"C:\Tasklumen\x\tasklumen-launcher.exe"),
    ];
    for value in others {
        pc.set(&value);
        assert!(pc.guard(&[OTHER_HASH]).0);
        assert_eq!(pc.value(), Some(value));
    }
}

fn places() -> (PathBuf, PathBuf) {
    let launcher = Install::at(r"C:\Program Files\Tasklumen".into()).launcher();
    (r"C:\Windows\System32".into(), launcher)
}

#[test]
fn both_tasks_fit_into_windows() {
    let (system32, launcher) = places();
    let hashes = [OTHER_HASH; 2];
    let [guard, check] = tasks(&system32, &launcher, &hashes).unwrap();
    assert_eq!((guard.name, guard.account), (task::GUARD, Account::System));
    assert_eq!((check.name, check.account), (task::CHECK, Account::Users));
    assert!(check.xml.contains(&format!(
        "<Command>{}</Command>\n      <Arguments>--selfcheck</Arguments>",
        launcher.display()
    )));
    // The guard needs the real keys. Windows allows `cmd.exe` 8,191 letters.
    for key in [registry::TASK_MANAGER_OPTIONS, registry::APPLOCKER_EXE] {
        assert!(guard.xml.contains(&format!(r#""HKLM\{key}""#)));
    }
    assert!(guard.xml.len() < 6_000, "{}", guard.xml.len());
    // Nothing of it may be in a folder where a user can write.
    let programs = guard.xml.matches(".exe").count();
    let of_windows = guard.xml.matches(r"C:\Windows\System32\").count();
    let others = [file::LAUNCHER, "taskmgr.exe"].map(|name| guard.xml.matches(name).count());
    assert_eq!(programs, of_windows + others.iter().sum::<usize>());
}

#[test]
fn a_guard_that_cannot_work_is_not_made() {
    let (system32, launcher) = places();
    for path in [
        r"C:\100%\x.exe",
        "C:\\a\"b.exe",
        r"C:\für\x.exe",
        "C:\\a\nb.exe",
    ] {
        let error = tasks(&system32, Path::new(path), &[OTHER_HASH]).unwrap_err();
        assert!(error.is(ERROR_BAD_PATHNAME), "{path}");
        assert!(tasks(Path::new(path), &launcher, &[OTHER_HASH]).is_err());
    }
    for hashes in [0, 3] {
        assert!(tasks(&system32, &launcher, &vec![OTHER_HASH; hashes]).is_err());
    }
}

#[test]
fn a_changed_task_is_noticed() {
    let (system32, launcher) = places();
    let [guard, check] = tasks(&system32, &launcher, &[OTHER_HASH]).unwrap();
    let is_fine = |changed: &str| is_as_meant(changed, &guard.xml);
    assert!(is_fine(&guard.xml));
    // Windows adds things.
    let more = "<Priority>7</Priority>\r\n  </Settings>";
    assert!(is_fine(&guard.xml.replace("</Settings>", more)));
    assert!(is_fine(
        &guard.xml.replace("<Author>", "<Date>2026</Date><Author>")
    ));
    assert!(is_fine(&guard.xml.replace('\n', "\r\n    ")));

    let hash = hex::encode(&OTHER_HASH);
    // Windows may put the parts in another order, in both texts.
    let triggers_last = |xml: &str| {
        let (head, rest) = xml.split_once("<Triggers>").unwrap();
        let (triggers, rest) = rest.split_once("</Triggers>").unwrap();
        let triggers = format!("<Triggers>{triggers}</Triggers><Actions");
        format!("{head}{}", rest.replace("<Actions", &triggers))
    };
    for (old, new) in [
        ("S-1-5-18", "S-1-5-19"),
        ("<BootTrigger><Enabled>true</Enabled></BootTrigger>", ""),
        ("<BootTrigger><Enabled>true", "<BootTrigger><Enabled>false"),
        ("<ExecutionTimeLimit>PT5M</ExecutionTimeLimit>", ""),
        (&hash, &hash.replace("a5", "a6")),
        ("cmd.exe</Command>", "cmd.com</Command>"),
    ] {
        let changed = guard.xml.replace(old, new);
        assert_ne!(changed, guard.xml);
        assert!(!is_fine(&changed), "{old}");
        let (changed, meant) = (triggers_last(&changed), triggers_last(&guard.xml));
        assert!(is_as_meant(&meant, &meant));
        assert!(!is_as_meant(&changed, &meant), "{old}");
    }
    assert!(!is_fine(&check.xml));
    assert!(!is_fine(""));
    assert!(!is_as_meant(&guard.xml, ""));
}
