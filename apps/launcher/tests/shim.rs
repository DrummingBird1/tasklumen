//! The small `tl.exe` starts the one of the current version. Here that one is a copy of `cmd.exe`,
//! because it does what its command line says.
#![cfg(windows)]

use std::fs::OpenOptions;
use std::io::{Read, Write, pipe};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use tasklumen_ipc::names::{exit, file, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::install::{Install, current_version};
use tasklumen_ipc::win::registry::{Hive, Lasting, Registry, Value};
use tasklumen_ipc::win::testing::FakeRegistry;
use tasklumen_launcher::win::shim::run_in;
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::Win32::System::Console::{CTRL_C_EVENT, GenerateConsoleCtrlEvent};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const NOTHING: [Option<OwnedHandle>; 3] = [None, None, None];

/// A PC with one installed version.
struct Pc {
    install: Install,
    machine: FakeRegistry,
}

impl Pc {
    fn new(folder: &Path) -> Self {
        let pc = Self {
            install: Install::at(folder.join("Tasklumen")),
            machine: FakeRegistry::new(),
        };
        pc.set_version("1.0.0");
        let version = AppVersion::new("1.0.0").unwrap();
        let folder = pc.install.version_folder(&version);
        fs::create_dir_all(&folder).unwrap();
        fs::copy(system32().unwrap().join("cmd.exe"), folder.join(file::CLI)).unwrap();
        pc
    }

    fn set_version(&self, version: &str) {
        let key = registry::MACHINE;
        self.machine.create_key(key, Lasting::Always).unwrap();
        let name = registry::CURRENT_VERSION;
        self.machine
            .write(key, name, &Value::from_text(version))
            .unwrap();
    }

    fn run(&self, line: &str, standard: [Option<OwnedHandle>; 3]) -> Option<u32> {
        let line: Vec<u16> = line.encode_utf16().collect();
        run_in(&self.machine, &self.install, &line, standard).unwrap()
    }
}

fn for_a_child(handle: impl Into<OwnedHandle>) -> Option<OwnedHandle> {
    let handle = handle.into();
    // SAFETY: the handle is open during the call.
    unsafe {
        SetHandleInformation(
            HANDLE(handle.as_raw_handle()),
            HANDLE_FLAG_INHERIT.0,
            HANDLE_FLAG_INHERIT,
        )
    }
    .unwrap();
    Some(handle)
}

#[test]
fn everything_is_passed_on() {
    let folder = tempfile::tempdir().unwrap();
    let (input, mut to_input) = pipe().unwrap();
    let (mut from_output, output) = pipe().unwrap();
    let (mut from_errors, errors) = pipe().unwrap();
    to_input.write_all(b"in\r\n").unwrap();
    drop(to_input);
    let standard = [for_a_child(input), for_a_child(output), for_a_child(errors)];
    // 259 is also what Windows says about a program that is still running.
    let line = r#""C:\Program Files\Tasklumen\tl.exe" /d /s /c "sort& echo "a  b"& echo err>&2& exit 259""#;
    assert_eq!(Pc::new(folder.path()).run(line, standard), Some(259));
    let mut text = String::new();
    from_output.read_to_string(&mut text).unwrap();
    assert_eq!(text, "in\r\n\"a  b\"\r\n");
    text.clear();
    from_errors.read_to_string(&mut text).unwrap();
    assert_eq!(text, "err\r\n");
}

#[test]
fn without_a_version_nothing_is_started() {
    let folder = tempfile::tempdir().unwrap();
    let pc = Pc::new(folder.path());
    let line = "tl /d /c exit 0";
    assert_eq!(pc.run(line, NOTHING), Some(0));
    for wrong in ["", "1.0", r"1.0.0\..\1.0.0", "1.0.0 ", "app-1.0.0"] {
        pc.set_version(wrong);
        assert_eq!(pc.run(line, NOTHING), None, "{wrong}");
    }
    let name = registry::CURRENT_VERSION;
    pc.machine.delete(registry::MACHINE, name).unwrap();
    assert_eq!(pc.run(line, NOTHING), None);
}

const PLAYS_THE_SHIM: &str = "TASKLUMEN_TEST_PLAYS_THE_SHIM";

/// This test a second time, in a process with a console of its own that nobody sees. There
/// [`folder_of_the_second_process`] gives it this folder.
fn second_process(test: &str, folder: &Path) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([test, "--exact", "--test-threads=1"])
        .env(PLAYS_THE_SHIM, folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0);
    command
}

fn folder_of_the_second_process() -> Option<PathBuf> {
    env::var_os(PLAYS_THE_SHIM).map(PathBuf::from)
}

#[test]
fn ctrl_c_is_for_the_other_one() {
    const ENDED_BY_CTRL_C: u32 = 0xc000_013a;
    let Some(folder) = folder_of_the_second_process() else {
        let folder = tempfile::tempdir().unwrap();
        let mut this = second_process("ctrl_c_is_for_the_other_one", folder.path());
        assert!(this.status().unwrap().success());
        return;
    };
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(1));
        // SAFETY: the call has no conditions. It reaches the programs of this console.
        unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) }.unwrap();
    });
    let code = Pc::new(&folder).run("tl /d /c ping -n 60 127.0.0.1", NOTHING);
    // The other one has ended because of it, and this one is still here to say so.
    assert_eq!(code, Some(ENDED_BY_CTRL_C));
}

#[test]
fn both_end_together() {
    const TRACE: &str = "trace";
    if let Some(folder) = folder_of_the_second_process() {
        // Nobody can delete the file as long as one of the two has it.
        let trace = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(folder.join(TRACE));
        // The other one waits for a line that never comes.
        let (input, _silent) = pipe().unwrap();
        let standard = [for_a_child(input), for_a_child(trace.unwrap()), None];
        Pc::new(&folder).run(r#"tl /d /s /c "echo x& set /p x=""#, standard);
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let trace = folder.path().join(TRACE);
    let mut this = second_process("both_end_together", folder.path())
        .spawn()
        .unwrap();
    soon(|| fs::metadata(&trace).is_ok_and(|trace| trace.len() > 0));
    assert!(fs::remove_file(&trace).is_err(), "both are gone");
    this.kill().unwrap();
    this.wait().unwrap();
    soon(|| fs::remove_file(&trace).is_ok());
    // Windows can hold the program itself a moment longer.
    soon(|| fs::remove_dir_all(folder.path()).is_ok());
}

fn soon(mut happens: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !happens() {
        assert!(begin.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_says_so_if_tasklumen_is_not_installed() {
    if current_version(&Hive::machine()).unwrap().is_some() {
        return;
    }
    let end = Command::new(env!("CARGO_BIN_EXE_tasklumen-shim"))
        .arg("why")
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .unwrap();
    assert_eq!(end.status.code(), Some(exit::NO_VERSION.cast_signed()));
    assert!(end.stdout.is_empty());
    assert_eq!(String::from_utf8(end.stderr).unwrap().lines().count(), 1);
}
