//! `tl.exe` in the folder of the installation. Other programs remember this path, so it has no
//! version in it. All that it does is to start the `tl.exe` of the current version, to pass on
//! what goes in and out, and to end as that one does.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsHandle, OwnedHandle};
use tasklumen_ipc::names::{arg, exit, file};
use tasklumen_ipc::win::error::{Context, Result};
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::harden;
use tasklumen_ipc::win::install::{Install, current_version};
use tasklumen_ipc::win::registry::{Hive, Registry};
use tasklumen_ipc::win::shell::start::Start;
use tasklumen_ipc::win::wide::{CommandLine, Wide};
use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, TRUE};
use windows::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleCtrlHandler,
};
use windows::Win32::System::Environment::GetCommandLineW;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{BOOL, PCWSTR};

/// Returns what the other one has returned. `None`: there is no current version.
pub(crate) fn run() -> Result<Option<u32>> {
    harden::at_start()?;
    let standard = [
        for_a_child(STD_INPUT_HANDLE)?,
        for_a_child(STD_OUTPUT_HANDLE)?,
        for_a_child(STD_ERROR_HANDLE)?,
    ];
    let line = own_command_line();
    // Setup checks every program of a version before that version is the current one.
    if is_self_check(&line) {
        return Ok(Some(exit::OK));
    }
    run_in(&Hive::machine(), &Install::of_this_pc()?, &line, standard)
}

/// `line` is the command line of this program. The other one gets no more handles than these.
#[doc(hidden)]
pub fn run_in(
    machine: &impl Registry,
    install: &Install,
    line: &[u16],
    standard: [Option<OwnedHandle>; 3],
) -> Result<Option<u32>> {
    let Some(version) = current_version(machine)? else {
        return Ok(None);
    };
    let program = install.version_folder(&version).join(file::CLI);
    let mut units = CommandLine::new(&program)?.finish()?.units().to_vec();
    units.pop();
    units.extend_from_slice(after_the_program(line));

    // SAFETY: the function has no conditions of its own and lives as long as the process.
    unsafe { SetConsoleCtrlHandler(Some(go_on), true) }.context("ignore Ctrl+C")?;
    let job = job_that_ends_with_us()?;
    let program = Start::with_command_line(&program, Wide::new(OsString::from_wide(&units))?)?
        .in_our_folder()
        .standard_handles(&standard)
        .in_job(job.as_handle())
        .run()?;
    program.wait(None)?;
    program.exit_code()
}

/// Windows tells every program of the console about Ctrl+C. The other one decides what happens,
/// and this one waits for it.
unsafe extern "system" fn go_on(_: u32) -> BOOL {
    TRUE
}

/// What follows the name of the program on a command line, with the space before it. Every program
/// finds its own name in this way: it ends at the first space that is not between quotes.
fn after_the_program(line: &[u16]) -> &[u16] {
    let mut quoted = false;
    let end = line.iter().position(|unit| match u8::try_from(*unit) {
        Ok(b'"') => {
            quoted = !quoted;
            false
        }
        Ok(b' ' | b'\t') => !quoted,
        _ => false,
    });
    end.and_then(|end| line.get(end..)).unwrap_or_default()
}

/// The command line asks for nothing but [`arg::SELF_CHECK`].
fn is_self_check(line: &[u16]) -> bool {
    String::from_utf16(after_the_program(line)).is_ok_and(|rest| rest.trim() == arg::SELF_CHECK)
}

fn own_command_line() -> Vec<u16> {
    // SAFETY: the call has no conditions.
    let line = unsafe { GetCommandLineW() };
    // SAFETY: the text ends with a 0, and nobody changes it as long as the process runs.
    unsafe { line.as_wide() }.to_vec()
}

/// Input, output or errors of this program, for the other one. `None`: we have none.
fn for_a_child(which: STD_HANDLE) -> Result<Option<OwnedHandle>> {
    let what = "pass on the input and the output";
    // SAFETY: the call has no conditions. The handle belongs to the process and is not closed.
    let ours = unsafe { GetStdHandle(which) }.unwrap_or_default();
    if ours.is_invalid() {
        return Ok(None);
    }
    let mut theirs = HANDLE::default();
    // SAFETY: the handle of this process is always there, `ours` is open as long as the process
    // runs, and the new one outlives the call.
    unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            ours,
            GetCurrentProcess(),
            &raw mut theirs,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
    }
    .context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    unsafe { own(theirs, what) }.map(Some)
}

/// If somebody ends this program, the other one must not go on alone. What that one starts does
/// not belong to the job: it can be the window of Tasklumen.
fn job_that_ends_with_us() -> Result<OwnedHandle> {
    let what = "tie two programs together";
    // SAFETY: without a name and a security descriptor there is nothing to get wrong.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let job = unsafe { own(job, what) }?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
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
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_name_of_the_program_is_exchanged() {
        for (line, rest) in [
            ("tl", ""),
            ("tl why", " why"),
            ("tl\twhy", "\twhy"),
            (r#""C:\Program Files\Tasklumen\tl.exe""#, ""),
            (
                r#""C:\Program Files\Tasklumen\tl.exe"  why --json"#,
                "  why --json",
            ),
            (r#"C:\Program" Files\"Tasklumen\tl.exe why"#, " why"),
            (r#"tl "a b" \"c d\""#, r#" "a b" \"c d\""#),
            (r#""tl why"#, ""),
            ("", ""),
            (" why", " why"),
        ] {
            let line: Vec<u16> = line.encode_utf16().collect();
            let found = String::from_utf16(after_the_program(&line)).unwrap();
            assert_eq!(found, rest);
        }
    }

    #[test]
    fn the_check_of_setup_is_answered_here() {
        for (line, check) in [
            ("tl --selfcheck", true),
            (r#""C:\Program Files\Tasklumen\tl.exe"  --selfcheck "#, true),
            ("tl", false),
            ("tl --selfcheck why", false),
            ("tl why --selfcheck", false),
            ("--selfcheck", false),
        ] {
            let line: Vec<u16> = line.encode_utf16().collect();
            assert_eq!(
                is_self_check(&line),
                check,
                "{}",
                String::from_utf16_lossy(&line)
            );
        }
    }
}
