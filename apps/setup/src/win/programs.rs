//! The programs of a version: a test of each one, the part of setup that only the new version
//! knows, and the end of those that do not work.

use crate::problem::Problem;
use std::ffi::OsString;
use std::io::Read;
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use tasklumen_ipc::names::{arg, exit, file};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::shell::start::Start;
use tasklumen_ipc::win::token::with_privilege;
use tasklumen_ipc::win::wide::from_units;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_TIMEOUT,
};
use windows::Win32::Security::SE_DEBUG_NAME;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, PROCESS_TERMINATE};
use windows::core::PCWSTR;

/// How long a program may look at itself.
const CHECK: Duration = Duration::from_secs(10);
/// How long the setup program of another version may take for its part.
const REGISTER: Duration = Duration::from_secs(60);
/// How long Windows may need to end a program.
const END: Duration = Duration::from_secs(5);

/// Longer than any reason that a setup program gives.
const MOST_TEXT: u64 = 1000;

/// Starts a program with [`arg::SELF_CHECK`], with our rights and without a window.
pub fn self_check(program: &Path) -> std::result::Result<(), Problem> {
    let started = Start::new(program, &[arg::SELF_CHECK])?
        .flags(CREATE_NO_WINDOW)
        .run()?;
    match result_of(&started, CHECK)? {
        Some(exit::OK) => Ok(()),
        code => Err(Problem::SelfCheck(program.to_owned(), code)),
    }
}

/// What the program has returned. `None`: it did not end in time, so we have ended it.
fn result_of(program: &Process, time: Duration) -> Result<Option<u32>> {
    if program.wait(Some(time))? {
        return program.exit_code();
    }
    end(program)?;
    Ok(None)
}

fn end(program: &Process) -> Result<()> {
    let ended = program.terminate(exit::FAILED_AND_UNDONE);
    if program.wait(Some(END))? {
        // It may have ended by itself just now, and then Windows refuses.
        return Ok(());
    }
    ended.and(Err(WinError::new("end a program", ERROR_TIMEOUT)))
}

/// Lets the setup program of a version do its part. If it cannot, it says why in one line.
pub fn register(setup: &Path, version: &AppVersion) -> std::result::Result<(), Problem> {
    let what = "start the setup program of a version";
    let mut child = Command::new(setup)
        .arg(arg::REGISTER)
        .current_dir(system32()?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .context(what)?;
    // If this does not work, it makes a difference only when somebody ends us.
    let _tie = tie_to_us(&child);
    let same = child.as_handle().try_clone_to_owned().context(what)?;
    let code = result_of(&Process::from_handle(same), REGISTER)?;
    if code == Some(exit::OK) {
        return Ok(());
    }
    let mut text = Vec::new();
    if let Some(errors) = child.stderr.take() {
        // It has ended, so everything is there already.
        let _ = errors.take(MOST_TEXT).read_to_end(&mut text);
    }
    let text = String::from_utf8_lossy(&text);
    let reason = match (text.lines().next(), code) {
        (Some(line), _) => line.to_owned(),
        (None, Some(code)) => format!("it returned {code}"),
        (None, None) => "it did not end".to_owned(),
    };
    Err(Problem::Register(version.clone(), reason))
}

/// As soon as the result is gone, the program ends. If somebody ends this setup, the next one begins
/// at once, and must not meet half of this one.
fn tie_to_us(program: &impl AsHandle) -> Result<OwnedHandle> {
    let what = "tie two programs together";
    // SAFETY: without a name and a security descriptor there is nothing to get wrong.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let job = unsafe { own(job, what) }?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the job is open, and the structure belongs to the class and outlives the call.
    unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    }
    .context(what)?;
    // SAFETY: both are open during the call.
    unsafe { AssignProcessToJobObject(raw(&job), raw(program)) }.context(what)?;
    Ok(job)
}

/// Ends every app and every `tl` of a version, in every Windows session. They belong to a version
/// that has just been installed and does not work, so nothing is lost.
pub fn end_all(install: &Install, version: &AppVersion) -> Result<()> {
    let names = [file::APP, file::CLI];
    let end_all = || {
        for (pid, name) in all()? {
            if !names.iter().any(|one| name.eq_ignore_ascii_case(one)) {
                continue;
            }
            let program = match Process::open(pid, PROCESS_TERMINATE) {
                // It has ended, or Windows protects it from us, and then it is none of ours.
                Err(error)
                    if error.is(ERROR_INVALID_PARAMETER) || error.is(ERROR_ACCESS_DENIED) =>
                {
                    continue;
                }
                program => program?,
            };
            if install.version_of(&program.image()?, &names).as_ref() == Some(version) {
                end(&program)?;
            }
        }
        Ok(())
    };
    // Without this privilege the programs of other users are out of reach.
    with_privilege(SE_DEBUG_NAME, end_all).or_else(|_| end_all())
}

/// The numbers of all processes, and the names of their programs.
fn all() -> Result<Vec<(u32, OsString)>> {
    let what = "list the processes";
    // SAFETY: the call has no conditions.
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let list = unsafe { own(list, what) }?;
    let mut found = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the list is open, and the entry has its size and outlives the call.
    let mut next = unsafe { Process32FirstW(raw(&list), &raw mut entry) };
    while next.is_ok() {
        found.push((entry.th32ProcessID, from_units(&entry.szExeFile)));
        // SAFETY: as above.
        next = unsafe { Process32NextW(raw(&list), &raw mut entry) };
    }
    match next.context(what) {
        Err(error) if !error.is(ERROR_NO_MORE_FILES) => Err(error),
        _ => Ok(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing::{end as close, running};
    use std::fs;

    #[test]
    fn only_the_programs_of_this_version_end() {
        let folder = tempfile::tempdir().unwrap();
        let install = Install::at(folder.path().to_owned());
        let version = AppVersion::new("1.4.0").unwrap();
        let place = |path: &str| running(&folder.path().join(path));
        let mut ours = [r"app-1.4.0\tasklumen.exe", r"app-1.4.0\tl.exe"].map(place);
        let others = [
            r"app-1.3.2\tasklumen.exe",
            r"app-1.4.0\tasklumen-service.exe",
            r"other\app-1.4.0\tasklumen.exe",
        ];
        let others = others.map(place);
        end_all(&install, &version).unwrap();
        for child in &mut ours {
            let code = child.wait().unwrap().code();
            assert_eq!(code, Some(exit::FAILED_AND_UNDONE.cast_signed()));
        }
        others.into_iter().for_each(close);
    }

    #[test]
    fn a_program_that_does_not_run_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name| folder.path().join(name);
        // This one knows nothing of our words and returns an error.
        fs::copy(system32().unwrap().join("find.exe"), place("a.exe")).unwrap();
        let found = self_check(&place("a.exe"));
        assert!(
            matches!(found, Err(Problem::SelfCheck(_, Some(code))) if code != 0),
            "{found:?}"
        );
        // What an antivirus may leave of a program.
        fs::write(place("b.exe"), "").unwrap();
        assert!(matches!(
            self_check(&place("b.exe")),
            Err(Problem::Windows(_))
        ));
        assert!(matches!(
            self_check(&place("c.exe")),
            Err(Problem::Windows(_))
        ));
    }

    #[test]
    fn a_program_that_hangs_is_ended() {
        let folder = tempfile::tempdir().unwrap();
        let mut child = running(&folder.path().join("a.exe"));
        let program = Process::from_handle(child.as_handle().try_clone_to_owned().unwrap());
        assert_eq!(result_of(&program, Duration::from_millis(50)), Ok(None));
        assert!(!program.is_running().unwrap());
        child.wait().unwrap();
    }

    #[test]
    fn the_other_setup_does_not_outlive_us() {
        let folder = tempfile::tempdir().unwrap();
        let mut child = running(&folder.path().join("a.exe"));
        let tie = tie_to_us(&child).unwrap();
        assert_eq!(child.try_wait().unwrap(), None);
        drop(tie);
        child.wait().unwrap();
    }

    #[test]
    fn the_reason_of_the_other_setup_is_kept() {
        let version = AppVersion::new("1.4.0").unwrap();
        // It does not know the word and says so in its own way.
        let setup = system32().unwrap().join("sort.exe");
        let Err(Problem::Register(of, reason)) = register(&setup, &version) else {
            panic!("it has understood us");
        };
        assert!(
            of == version && !reason.is_empty() && !reason.contains('\n'),
            "{reason}"
        );
    }
}
