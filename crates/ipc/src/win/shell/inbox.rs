//! Opening Windows Task Manager itself, also while Windows starts our launcher in its place, and
//! looking at which of the two Windows starts.

use super::start::{Environment, Start, Suspended};
use crate::ids::Nonce;
use crate::names::{arg, exit, file, object};
use crate::win::error::{Context, Result, WinError};
use crate::win::event::Event;
use crate::win::file::FileId;
use crate::win::folders::system32;
use crate::win::install::Install;
use crate::win::process::Process;
use crate::win::registry::Hive;
use crate::win::replacement::Replacement;
use crate::win::tasks;
use crate::win::token::Token;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{
    ERROR_ELEVATION_REQUIRED, ERROR_INVALID_FUNCTION, ERROR_NOT_FOUND, ERROR_TIMEOUT,
};
use windows::Win32::Security::TOKEN_DUPLICATE;
use windows::Win32::System::Diagnostics::Debug::{
    DebugActiveProcessStop, DebugSetProcessKillOnExit,
};
use windows::Win32::System::Threading::{DEBUG_ONLY_THIS_PROCESS, PROCESS_CREATION_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

const WHAT: &str = "open Windows Task Manager";

/// How long Windows may need until it starts our launcher a second time.
const SECOND_LAUNCHER: Duration = Duration::from_secs(15);

/// Opens Windows Task Manager.
///
/// The installed launcher does it. If that cannot be started although Windows would start it, the
/// guard task puts Windows in order first, and then this program opens Windows Task Manager
/// itself. That takes up to 3 seconds, so this is nothing for a thread that has a window.
pub fn open_inbox() -> Result<Opened> {
    if launcher_opens_it().unwrap_or(false) {
        return Ok(Opened(None));
    }
    if matches!(Replacement::of(&Hive::machine()), Ok(Replacement::Ours)) {
        // Whether that has worked or not, the way that follows does not need it. Only Windows does,
        // if it has to ask for administrator rights.
        let _ = tasks::run_guard(Duration::from_secs(3));
    }
    Inbox::of_windows()?.open()
}

/// Whether the launcher has done it or still does. One that cannot run here ends at once.
fn launcher_opens_it() -> Result<bool> {
    let launcher = Install::of_this_pc()?.launcher();
    let launcher = Start::new(&launcher, &[arg::INBOX])?.run()?;
    launcher.wait(Some(Duration::from_secs(1)))?;
    Ok(matches!(launcher.exit_code()?, None | Some(exit::OK)))
}

/// Windows Task Manager was started.
///
/// If it asks for administrator rights, Windows starts our launcher a second time, and as long as
/// this exists, the launcher knows what to do.
#[derive(Debug)]
#[must_use = "without it, Tasklumen may open in place of Windows Task Manager"]
pub struct Opened(Option<Event>);

impl Opened {
    /// Waits as long as that can happen, 15 seconds at most, and not at all if the launcher does
    /// the waiting. A program that goes on running does this on a thread of its own.
    pub fn wait(self) {
        if let Some(marker) = self.0 {
            let _ = marker.wait(SECOND_LAUNCHER);
        }
    }
}

/// How this program itself opens Windows Task Manager. Only for the launcher: everybody else calls
/// [`open_inbox`].
#[derive(Clone, Debug)]
pub struct Inbox {
    program: PathBuf,
    /// The event that exists while somebody opens it.
    marker: String,
    /// Whether this process has administrator rights.
    elevated: bool,
    flags: PROCESS_CREATION_FLAGS,
}

impl Inbox {
    pub fn of_windows() -> Result<Self> {
        let facts = Token::of_this_process().and_then(|token| token.facts());
        Ok(Self {
            program: system32()?.join(file::TASK_MANAGER),
            marker: object::INBOX_BYPASS.to_owned(),
            elevated: facts.is_ok_and(|facts| facts.elevated),
            flags: PROCESS_CREATION_FLAGS(0),
        })
    }

    /// Opens another program, with another marker, as if it had these rights.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(program: &Path, marker: &str, elevated: bool) -> Self {
        Self {
            program: program.to_owned(),
            marker: marker.to_owned(),
            elevated,
            flags: windows::Win32::System::Threading::CREATE_NO_WINDOW,
        }
    }

    /// Whether somebody opens it at this moment. A launcher that Windows starts now must not open
    /// Tasklumen. If we may not look, somebody is there.
    pub fn is_being_opened(&self) -> bool {
        !matches!(Event::open(&self.marker), Ok(None))
    }

    /// At most two launchers take part. The first one has no administrator rights, and Windows may
    /// want them for its Task Manager. The second one has them, so it always gets to the end.
    pub fn open(&self) -> Result<Opened> {
        if self.elevated
            && let Ok(Some(marker)) = Event::open(&self.marker)
        {
            self.start()?;
            // The first launcher waits for this.
            let _ = marker.set();
            return Ok(Opened(None));
        }

        // Without a marker, the second launcher opens Tasklumen. That is better than nothing.
        let marker = Event::create(&self.marker).ok().map(|marker| marker.event);
        if let Some(marker) = &marker {
            // An earlier one may still hold it.
            let _ = marker.reset();
        }
        match self.start() {
            // With our rights it does not ask for more.
            Ok(()) => Ok(Opened(marker.filter(|_| !self.elevated))),
            Err(error) if error.is(ERROR_ELEVATION_REQUIRED) && !self.elevated => {
                // With any other verb Windows would look into the registry before it looks at the
                // rights, and start a launcher without rights again and again.
                let started = Process::start_as_administrator(&self.program, &[], None)?;
                // If the user said no, there is nothing to wait for.
                Ok(Opened(marker.filter(|_| started.is_some())))
            }
            Err(error) => Err(error),
        }
    }

    fn start(&self) -> Result<()> {
        // A program that is started to be debugged uses a slower memory without this variable.
        let environment = Process::current()
            .and_then(|this| this.token(TOKEN_DUPLICATE))
            .and_then(|token| Environment::of(&token))
            .map(|environment| environment.with("_NO_DEBUG_HEAP", "1"));
        let mut start = Start::new(&self.program, &[])?.flags(self.flags);
        if let Ok(environment) = &environment {
            start = start.environment(environment);
        }
        start_itself(start).map(drop)
    }
}

/// Starts this very program, also if the registry says that Windows shall start another one in its
/// place. Windows does not look there for a program that somebody wants to debug.
fn start_itself(start: Start<'_>) -> Result<Process> {
    let act = || {
        let process = start.flags(DEBUG_ONLY_THIS_PROCESS).run()?;
        match let_go(&process) {
            Ok(()) => Ok(process),
            Err(error) => {
                // It would stand still for ever.
                let _ = process.terminate(1);
                Err(error)
            }
        }
    };
    // The thread that starts the program becomes its debugger, so it is one that ends here.
    thread::scope(|scope| {
        let thread = thread::Builder::new().spawn_scoped(scope, act);
        let result = thread.context(WHAT)?.join();
        result.unwrap_or(Err(WinError::new(WHAT, ERROR_INVALID_FUNCTION)))
    })
}

/// Stops debugging a program that this thread has started.
fn let_go(process: &Process) -> Result<()> {
    let pid = process.id()?.pid;
    // SAFETY: the call has no conditions. It means the programs that this thread debugs.
    unsafe { DebugSetProcessKillOnExit(false) }.context(WHAT)?;
    // SAFETY: the call has no conditions. The process is still open, so the number is still its
    // own.
    unsafe { DebugActiveProcessStop(pid) }.context(WHAT)?;
    // This fails if we may not come to the front ourselves. The program runs anyway.
    // SAFETY: the call has no conditions.
    let _ = unsafe { AllowSetForegroundWindow(pid) };
    Ok(())
}

/// Asks Windows for its Task Manager, as every program does. What comes is the program that Windows
/// has been told to start, and it has not run yet.
pub fn ask_windows(arguments: &[&str]) -> Result<Suspended> {
    let program = system32()?.join(file::TASK_MANAGER);
    Start::new(&program, arguments)?.suspended()
}

/// Asks Windows for its Task Manager, and succeeds if the installed launcher comes and says that it
/// would open Tasklumen. Nothing opens, also if this fails.
///
/// The launcher says it with the event [`object::self_test`], which must exist.
pub fn test_replacement(nonce: Nonce, timeout: Duration) -> Result<()> {
    let launcher = Install::of_this_pc()?.launcher();
    let program = ask_windows(&[&format!("{}{nonce}", arg::SELF_TEST)])?;
    let_it_answer(program, &launcher, timeout)
}

fn let_it_answer(program: Suspended, launcher: &Path, timeout: Duration) -> Result<()> {
    let what = "open Tasklumen in place of Windows Task Manager";
    if FileId::of_path(&program.process().image()?)? != FileId::of_path(launcher)? {
        return Err(WinError::new(what, ERROR_NOT_FOUND));
    }
    let program = program.run()?;
    if !program.wait(Some(timeout))? {
        let _ = program.terminate(1);
        return Err(WinError::new(what, ERROR_TIMEOUT));
    }
    match program.exit_code()? {
        Some(exit::OK) => Ok(()),
        _ => Err(WinError::new(what, ERROR_INVALID_FUNCTION)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing;
    use crate::win::wide::Wide;
    use crate::win::{clock, random};
    use windows::Win32::System::Threading::{CREATE_NO_WINDOW, PROCESS_ACCESS_RIGHTS};

    const MINUTE: Option<Duration> = Some(Duration::from_secs(60));

    fn command<'a>(command: &str) -> Start<'a> {
        let program = system32().unwrap().join("cmd.exe");
        let line = format!(r#"cmd.exe /d /s /c "{command}""#);
        Start::with_command_line(&program, Wide::new(line).unwrap())
            .unwrap()
            .flags(CREATE_NO_WINDOW)
    }

    /// Opens a program that does nothing and needs no arguments.
    fn inbox(marker: &str, elevated: bool) -> Inbox {
        let program = system32().unwrap().join("hostname.exe");
        Inbox::for_test(&program, marker, elevated)
    }

    fn marker() -> String {
        format!(r"Local\Tasklumen.Test.{}", random::nonce().unwrap())
    }

    #[test]
    fn a_program_that_we_start_to_debug_runs_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("trace");
        let trace = format!(
            r#"ping -n 2 127.0.0.1 > nul & echo x > "{}" & exit 7"#,
            file.display()
        );
        let program = start_itself(command(&trace)).unwrap();
        assert!(program.is_running().unwrap());
        assert!(program.wait(MINUTE).unwrap());
        assert_eq!(program.exit_code(), Ok(Some(7)));
        assert!(file.exists());
    }

    #[test]
    fn it_lives_longer_than_the_program_that_started_it() {
        let this = "win::shell::inbox::tests::it_lives_longer_than_the_program_that_started_it";
        let Some(end) = testing::child(this) else {
            let program = start_itself(command("ping -n 4 127.0.0.1 > nul & exit 7")).unwrap();
            std::process::exit(program.id().unwrap().pid as i32);
        };
        let pid = end.code().unwrap() as u32;
        let program = Process::open(pid, PROCESS_ACCESS_RIGHTS(0)).unwrap();
        assert!(program.wait(MINUTE).unwrap());
        assert_eq!(program.exit_code(), Ok(Some(7)));
    }

    #[test]
    fn the_second_launcher_tells_the_first_one() {
        let name = marker();
        assert!(!inbox(&name, false).is_being_opened());
        let first = inbox(&name, false).open().unwrap();
        assert!(inbox(&name, true).is_being_opened());
        let marker = Event::open(&name).unwrap().unwrap();
        assert_eq!(marker.wait(Duration::ZERO), Ok(false));

        let second = inbox(&name, true).open().unwrap();
        assert!(second.0.is_none());
        assert_eq!(marker.wait(Duration::ZERO), Ok(true));
        let start = clock::now();
        first.wait();
        assert!(clock::now().since(start) < Duration::from_secs(5));

        // Somebody asks again, and the old marker is still there.
        let again = inbox(&name, false).open().unwrap();
        assert_eq!(marker.wait(Duration::ZERO), Ok(false));
        drop((again, marker));
        assert!(!inbox(&name, false).is_being_opened());

        // With administrator rights there is never a second one.
        let alone = inbox(&name, true).open().unwrap();
        assert!(alone.0.is_none());
        assert!(!inbox(&name, true).is_being_opened());
    }

    #[test]
    fn a_second_launcher_that_fails_says_nothing() {
        let name = marker();
        let marker = Event::create(&name).unwrap().event;
        let folder = tempfile::tempdir().unwrap();
        let missing = Inbox::for_test(&folder.path().join("x.exe"), &name, true);
        assert!(missing.open().is_err());
        assert_eq!(marker.wait(Duration::ZERO), Ok(false));
    }

    #[test]
    fn somebody_is_there_if_we_may_not_look() {
        use crate::win::handle::own;
        use crate::win::sd::LocalSd;
        use windows::Win32::System::Threading::CreateEventW;

        let name = marker();
        let nobody = LocalSd::new("D:").unwrap();
        let wide = Wide::new(&name).unwrap();
        let attributes = Some(std::ptr::from_ref(nobody.attributes()));
        // SAFETY: the name ends with a 0, and the security descriptor outlives the call.
        let event = unsafe { CreateEventW(attributes, true, false, wide.pcwstr()) }.unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let _event = unsafe { own(event, "an event") }.unwrap();
        for elevated in [false, true] {
            let inbox = inbox(&name, elevated);
            assert!(inbox.is_being_opened());
            assert!(inbox.open().unwrap().0.is_none());
        }
    }

    #[test]
    fn only_the_launcher_may_answer() {
        let cmd = system32().unwrap().join("cmd.exe");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("trace");
        let trace = format!(r#"echo x > "{}""#, file.display());
        let other = std::env::current_exe().unwrap();
        let second = Duration::from_secs(1);
        let program = command(&trace).suspended().unwrap();
        let error = let_it_answer(program, &other, second).unwrap_err();
        assert!(error.is(ERROR_NOT_FOUND));
        assert!(!file.exists());

        let answer = |order: &str, timeout| {
            let program = command(order).suspended().unwrap();
            let_it_answer(program, &cmd, timeout)
        };
        assert_eq!(answer("exit 0", second * 60), Ok(()));
        assert!(
            answer("exit 1", second * 60)
                .unwrap_err()
                .is(ERROR_INVALID_FUNCTION)
        );
        let late = answer("ping -n 60 127.0.0.1 > nul", second);
        assert!(late.unwrap_err().is(ERROR_TIMEOUT));
    }
}
