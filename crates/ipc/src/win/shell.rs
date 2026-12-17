//! Starting a program as the user who is signed in, and opening Windows Task Manager although
//! Tasklumen has taken its place.

pub mod inbox;
pub mod start;

pub use inbox::{Opened, open_inbox};

use self::start::{Environment, Start, Suspended};
use super::error::{Context, Result, WinError};
use super::file::FileId;
use super::folders::system32;
use super::handle::{own, raw};
use super::process::Process;
use super::token::{Integrity, Split, TokenFacts, with_privilege};
use super::wide::from_units;
use std::path::Path;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NO_MORE_FILES, ERROR_NOT_FOUND};
use windows::Win32::Security::{SE_DEBUG_NAME, TOKEN_ACCESS_MASK, TOKEN_DUPLICATE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATE_PROCESS, PROCESS_CREATION_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
};

const NOTHING_MORE: TOKEN_ACCESS_MASK = TOKEN_ACCESS_MASK(0);

/// Whose rights a program gets that belongs on the desktop of the user.
#[derive(Debug)]
pub enum Shell {
    /// Explorer, or another program of Windows with the same rights. Its user may be somebody else
    /// than ours, because administrator rights can come from another account.
    Medium(Process),
    /// Nobody here has less rights than we: UAC is off, or this is the built-in administrator.
    AlsoElevated,
    /// There is none, or we may not use it. Then nothing can be started as the user.
    Missing(WinError),
}

/// Looks for the shell in the Windows session of this process.
pub fn find() -> Shell {
    look().unwrap_or_else(Shell::Missing)
}

/// They run in every Windows session with the rights of the user, also while Explorer does not.
const OTHERS: [&str; 2] = ["sihost.exe", "taskhostw.exe"];

fn look() -> Result<Shell> {
    let session = session_of(std::process::id())?;
    let mut also_elevated = false;
    let mut reason = None;
    let mut look_at = |pid: u32, program: Option<FileId>| {
        match open(pid, program) {
            Ok(Some((process, facts))) if is_medium(&facts) && facts.session == session => {
                return Some(process);
            }
            // With another kind of token, somebody with less rights must be there as well.
            Ok(Some((_, facts))) => also_elevated |= facts.elevated && facts.split == Split::None,
            Ok(None) => {}
            Err(error) => _ = reason.get_or_insert(error),
        }
        None
    };

    if let Some(process) = owner_of_the_desktop().and_then(|pid| look_at(pid, None)) {
        return Ok(Shell::Medium(process));
    }
    for name in OTHERS {
        // Everybody can give this name to a program, but not this file.
        let program = FileId::of_path(&system32()?.join(name))?;
        for pid in named(name)? {
            if session_of(pid) == Ok(session)
                && let Some(process) = look_at(pid, Some(program))
            {
                return Ok(Shell::Medium(process));
            }
        }
    }
    let nobody = WinError::new("find the shell of the user", ERROR_NOT_FOUND);
    Ok(if also_elevated {
        Shell::AlsoElevated
    } else {
        Shell::Missing(reason.unwrap_or(nobody))
    })
}

/// `None`: it is not this program.
fn open(pid: u32, program: Option<FileId>) -> Result<Option<(Process, TokenFacts)>> {
    let process = open_also_of_others(|| Process::open(pid, PROCESS_CREATE_PROCESS))?;
    if let Some(program) = program
        && FileId::of_path(&process.image()?)? != program
    {
        return Ok(None);
    }
    let facts = process.token(NOTHING_MORE)?.facts()?;
    Ok(Some((process, facts)))
}

/// Administrator rights can come from another account than the one that is signed in. Windows then
/// lets us open his programs only with this privilege.
pub(super) fn open_also_of_others(open: impl Fn() -> Result<Process>) -> Result<Process> {
    match open() {
        Err(error) if error.is(ERROR_ACCESS_DENIED) => {
            with_privilege(SE_DEBUG_NAME, open).map_err(|_| error)
        }
        result => result,
    }
}

/// What the programs on the desktop of a user have.
fn is_medium(facts: &TokenFacts) -> bool {
    !facts.elevated && !facts.app_container && facts.integrity == Integrity::MEDIUM
}

/// The process that shows the desktop and the taskbar.
fn owner_of_the_desktop() -> Option<u32> {
    let mut pid = 0;
    // SAFETY: the number outlives the call. A window that is none makes it fail and no more.
    let thread = unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&raw mut pid)) };
    (thread != 0).then_some(pid)
}

pub(super) fn session_of(pid: u32) -> Result<u32> {
    let mut session = 0;
    // SAFETY: the number outlives the call.
    unsafe { ProcessIdToSessionId(pid, &raw mut session) }
        .context("read the session of a process")?;
    Ok(session)
}

/// All processes whose program has this name.
fn named(name: &str) -> Result<Vec<u32>> {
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
        if from_units(&entry.szExeFile).eq_ignore_ascii_case(name) {
            found.push(entry.th32ProcessID);
        }
        // SAFETY: as above.
        next = unsafe { Process32NextW(raw(&list), &raw mut entry) };
    }
    match next.context(what) {
        Err(error) if !error.is(ERROR_NO_MORE_FILES) => Err(error),
        _ => Ok(found),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Normal,
    /// Somebody waits for a window while the PC is busy.
    High,
}

/// Starts one of our own programs with the rights of the shell, and lets it bring its window to
/// the front.
///
/// Its user, its Windows session and its rights are checked before it runs. It gets no handle, the
/// environment of the user and not ours, and System32 as its folder. With [`Shell::AlsoElevated`]
/// it is started directly.
pub fn start_as_user(
    shell: &Shell,
    program: &Path,
    arguments: &[&str],
    speed: Speed,
) -> Result<Process> {
    let parent = match shell {
        Shell::Medium(process) => Some(process),
        Shell::AlsoElevated => None,
        Shell::Missing(error) => return Err(*error),
    };
    prepare(parent, program, arguments, speed, NO_FLAGS)?.let_go()
}

/// The same with the rights that this program has itself.
pub fn start_with_our_rights(program: &Path, arguments: &[&str], speed: Speed) -> Result<Process> {
    prepare(None, program, arguments, speed, NO_FLAGS)?.let_go()
}

const NO_FLAGS: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(0);

/// Exists, but has not run yet. If this is dropped, it never will.
struct Prepared {
    program: Suspended,
    /// The process whose rights it is meant to have.
    model: TokenFacts,
}

/// `parent`: the rights are his and not ours.
fn prepare(
    parent: Option<&Process>,
    program: &Path,
    arguments: &[&str],
    speed: Speed,
    flags: PROCESS_CREATION_FLAGS,
) -> Result<Prepared> {
    let this = Process::current()?;
    let model = parent.unwrap_or(&this);
    let token = model
        .token(TOKEN_DUPLICATE)
        .or_else(|_| model.token(NOTHING_MORE))?;
    let environment = Environment::of(&token)?;
    let speed = match speed {
        Speed::Normal => NORMAL_PRIORITY_CLASS,
        Speed::High => HIGH_PRIORITY_CLASS,
    };
    let mut start = Start::new(program, arguments)?
        .on_the_desktop_of_the_user()?
        .environment(&environment)
        .flags(speed | flags);
    if let Some(parent) = parent {
        start = start.child_of(parent);
    }
    Ok(Prepared {
        program: start.suspended()?,
        model: token.facts()?,
    })
}

impl Prepared {
    fn let_go(self) -> Result<Process> {
        let process = self.program.process();
        let facts = process.token(NOTHING_MORE)?.facts()?;
        if !has_the_rights_of(&facts, &self.model) {
            let what = "give a program the rights of the user";
            return Err(WinError::new(what, ERROR_ACCESS_DENIED));
        }
        // This fails if we may not come to the front ourselves. The program runs anyway.
        // SAFETY: the call has no conditions.
        let _ = unsafe { AllowSetForegroundWindow(process.id()?.pid) };
        self.program.run()
    }
}

fn has_the_rights_of(program: &TokenFacts, model: &TokenFacts) -> bool {
    program.user == model.user
        && program.session == model.session
        && program.elevated == model.elevated
        && program.integrity == model.integrity
        && program.app_container == model.app_container
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::token::Token;
    use std::time::Duration;
    use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, GetPriorityClass, PROCESS_ACCESS_RIGHTS,
    };

    const MINUTE: Option<Duration> = Some(Duration::from_secs(60));

    fn prepared(shell: Option<&Process>, speed: Speed) -> Prepared {
        let program = system32().unwrap().join("cmd.exe");
        let arguments = ["/d", "/c", "exit", "7"];
        prepare(shell, &program, &arguments, speed, CREATE_NO_WINDOW).unwrap()
    }

    #[test]
    fn a_program_gets_the_rights_of_the_shell() {
        let ours = Token::of_this_process().unwrap().facts().unwrap();
        match find() {
            Shell::Medium(shell) => {
                let facts = shell.token(NOTHING_MORE).unwrap().facts().unwrap();
                assert!(is_medium(&facts) && facts.session == ours.session);
                let program = prepared(Some(&shell), Speed::High).let_go().unwrap();
                let its = program.token(NOTHING_MORE).unwrap().facts();
                assert!(program.wait(MINUTE).unwrap());
                assert_eq!(program.exit_code(), Ok(Some(7)));
                // It may have ended before we could look.
                if let Ok(its) = its {
                    assert!(is_medium(&its) && its.user == facts.user);
                }
            }
            // A disposable machine has no desktop, or its only user is an administrator.
            Shell::AlsoElevated => assert!(ours.elevated),
            Shell::Missing(error) => {
                let shell = Shell::Missing(error);
                let program = system32().unwrap().join("cmd.exe");
                let result = start_as_user(&shell, &program, &[], Speed::Normal);
                assert_eq!(result.unwrap_err(), error);
            }
        }
    }

    #[test]
    fn a_program_with_other_rights_never_runs() {
        let mut prepared = prepared(None, Speed::Normal);
        let id = prepared.program.process().id().unwrap();
        let process = Process::open_exact(id, PROCESS_ACCESS_RIGHTS(0))
            .unwrap()
            .unwrap();
        prepared.model.elevated = !prepared.model.elevated;
        assert!(prepared.let_go().unwrap_err().is(ERROR_ACCESS_DENIED));
        assert!(process.wait(MINUTE).unwrap());
        assert_eq!(process.exit_code(), Ok(Some(1)));
    }

    #[test]
    fn every_right_is_compared() {
        let model = Token::of_this_process().unwrap().facts().unwrap();
        assert!(has_the_rights_of(&model, &model));
        let others: [fn(&mut TokenFacts); 5] = [
            |facts| facts.user = crate::win::sid::Sid::SYSTEM,
            |facts| facts.session = facts.session.wrapping_add(1),
            |facts| facts.elevated = !facts.elevated,
            |facts| facts.integrity = Integrity(facts.integrity.0 + 0x100),
            |facts| facts.app_container = !facts.app_container,
        ];
        for other in others {
            let mut facts = model;
            other(&mut facts);
            assert!(!has_the_rights_of(&facts, &model), "{facts:?}");
        }
    }

    #[test]
    fn the_speed_is_the_one_that_was_asked_for() {
        for (speed, class) in [
            (Speed::Normal, NORMAL_PRIORITY_CLASS),
            (Speed::High, HIGH_PRIORITY_CLASS),
        ] {
            let prepared = prepared(None, speed);
            // SAFETY: the process is open during the call.
            let found = unsafe { GetPriorityClass(raw(prepared.program.process())) };
            assert_eq!(found, class.0);
            assert_eq!(prepared.let_go().unwrap().wait(MINUTE), Ok(true));
        }
    }

    #[test]
    fn processes_are_found_by_name() {
        let name = std::env::current_exe().unwrap();
        let name = name.file_name().unwrap().to_str().unwrap().to_uppercase();
        assert!(named(&name).unwrap().contains(&std::process::id()));
        assert_eq!(named("no such program.exe"), Ok(Vec::new()));
        assert!(
            session_of(u32::MAX)
                .unwrap_err()
                .is(ERROR_INVALID_PARAMETER)
        );
    }
}
