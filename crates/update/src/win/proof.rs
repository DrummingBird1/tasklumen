//! Whether a new version works on this PC. The old one is given up only after that, by setup for
//! the installed copy and by the old app for a copy of the user.

#[cfg(test)]
mod tests;

use std::fmt;
use std::os::windows::io::AsHandle;
use std::path::Path;
use std::thread;
use std::time::Duration;
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::instance::{AppReply, AppRequest, AppStatus};
use tasklumen_ipc::names::{arg, exit, object};
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::instance::{AskError, Found, Running, find_at};
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::wait::wait_any;
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, ERROR_TIMEOUT};
use windows::Win32::System::Threading::PROCESS_TERMINATE;
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

/// How long a new version has to prove itself.
pub const TIME: Duration = Duration::from_secs(30);

/// How long one answer may take.
const ANSWER: Duration = Duration::from_secs(5);

/// Between two questions. Some values need a second look at the PC before they are there.
const PAUSE: Duration = Duration::from_millis(250);

/// Starts the app of a new version and waits until its window is there and it says that it has
/// real values. The old app must have ended, or have given up its place as the one Tasklumen of
/// this Windows session.
///
/// `start` starts it with these words on its command line. `is_new` says whether a program belongs
/// to the new version, because the shortcut may have started it first, or another copy. `old` is
/// what the version before has said about itself: what it could not read either does not count.
///
/// After [`NotProven`] the new app may still be running: see [`end`].
pub fn prove(
    start: impl FnOnce(&[&str]) -> Result<Process>,
    is_new: impl Fn(&Path) -> bool,
    old: Option<&AppStatus>,
) -> std::result::Result<(), NotProven> {
    prove_at(object::INSTANCE, TIME, start, is_new, old)
}

/// With another name for the entry of the instance, so that a test never meets the Tasklumen of
/// the user.
fn prove_at(
    name: &str,
    time: Duration,
    start: impl FnOnce(&[&str]) -> Result<Process>,
    is_new: impl Fn(&Path) -> bool,
    old: Option<&AppStatus>,
) -> std::result::Result<(), NotProven> {
    let nonce = random::nonce()?;
    let ready = Event::create(&object::ready(nonce))?.event;
    let app = start(&[arg::READY, &nonce.to_string()]).map_err(NotProven::NotStarted)?;
    let until = Deadline::after(time);
    wait_for_window(&ready, &app, &until)?;
    loop {
        let reason = match find_at(name)? {
            Found::Running(running) => match ask(&running, &is_new, old, &until) {
                Err(reason) if reason != NotProven::OtherCopy => reason,
                result => return result,
            },
            Found::Unreachable => NotProven::OtherCopy,
            Found::Nobody => match app.exit_code()? {
                Some(code) => return Err(NotProven::Ended(code)),
                None => NotProven::NoData,
            },
        };
        if until.rest().is_zero() {
            return Err(reason);
        }
        thread::sleep(PAUSE);
    }
}

fn wait_for_window(
    ready: &Event,
    app: &Process,
    until: &Deadline,
) -> std::result::Result<(), NotProven> {
    let both = [ready.as_handle(), app.as_handle()];
    let is_there = match wait_any(&both, Some(until.rest()))? {
        Some(0) => true,
        Some(_) => match app.exit_code()? {
            // Somebody has started another one meanwhile, and this one has asked it to show its
            // window. So now that one sets the event.
            Some(exit::OK) | None => ready.wait(until.rest())?,
            Some(code) => return Err(NotProven::Ended(code)),
        },
        None => false,
    };
    if is_there {
        Ok(())
    } else {
        Err(NotProven::NoWindow)
    }
}

fn ask(
    running: &Running,
    is_new: &impl Fn(&Path) -> bool,
    old: Option<&AppStatus>,
    until: &Deadline,
) -> std::result::Result<(), NotProven> {
    if !is_new(&running.process.image()?) {
        return Err(NotProven::OtherCopy);
    }
    // One whose window came at the last moment still gets a question.
    let time = until.rest().clamp(Duration::from_secs(1), ANSWER);
    match running.ask(&AppRequest::Status, time) {
        Ok(AppReply::Status(status)) if status.proves_itself(old) => Ok(()),
        Err(AskError::Windows(error)) => Err(error.into()),
        _ => Err(NotProven::NoData),
    }
}

/// Ends the app of a new version that has not proven itself: the one that `start` has started, and
/// the one Tasklumen of this Windows session if it `is_new` too. After that the old files can come
/// back. Nothing is lost, because before its proof no version changes a file that the old one could
/// not read afterwards.
pub fn end(app: ProcId, is_new: impl Fn(&Path) -> bool) -> Result<()> {
    end_at(object::INSTANCE, app, is_new)
}

fn end_at(name: &str, app: ProcId, is_new: impl Fn(&Path) -> bool) -> Result<()> {
    end_one(app)?;
    if let Found::Running(running) = find_at(name)? {
        let id = running.info.process;
        // The old app has the same path as the new one.
        if id.pid != std::process::id() && is_new(&running.process.image()?) {
            end_one(id)?;
        }
    }
    Ok(())
}

fn end_one(app: ProcId) -> Result<()> {
    let process = match Process::open_exact(app, PROCESS_TERMINATE) {
        // There is no process with this number.
        Err(error) if error.is(ERROR_INVALID_PARAMETER) => None,
        process => process?,
    };
    let Some(process) = process else {
        return Ok(());
    };
    if !process.is_running()? {
        return Ok(());
    }
    match process.terminate(exit::NO_WINDOW) {
        // It may have ended by itself just now, and then Windows refuses.
        Err(error) if !process.wait(Some(ANSWER))? => Err(error),
        Ok(()) if !process.wait(Some(ANSWER))? => {
            Err(WinError::new("wait for the end of the app", ERROR_TIMEOUT))
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotProven {
    NotStarted(WinError),
    /// It ended by itself and returned this.
    Ended(u32),
    /// Its window was not there in time.
    NoWindow,
    /// It gave no answer, or it cannot read something that the version before could.
    NoData,
    /// The one that runs now is another copy of Tasklumen, or that of another account.
    OtherCopy,
    Windows(WinError),
}

impl From<WinError> for NotProven {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

/// For the result of setup and for a report.
impl fmt::Display for NotProven {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStarted(error) => write!(f, "the new version did not start: {error}"),
            Self::Ended(code) => write!(f, "the new version ended with {code}"),
            Self::NoWindow => f.write_str("the new version did not open its window in time"),
            Self::NoData => f.write_str("the new version cannot read the data of this PC"),
            Self::OtherCopy => f.write_str("another copy of Tasklumen is running"),
            Self::Windows(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for NotProven {}

/// The end of a waiting time. Whatever time the PC sleeps meanwhile does not count, as in the
/// waiting times of Windows.
struct Deadline(Duration);

impl Deadline {
    fn after(time: Duration) -> Self {
        Self(awake().saturating_add(time))
    }

    fn rest(&self) -> Duration {
        self.0.saturating_sub(awake())
    }
}

/// How long the PC has been awake since Windows started.
fn awake() -> Duration {
    let mut time = 0;
    // SAFETY: the number outlives the call. It fails only without one.
    let _ = unsafe { QueryUnbiasedInterruptTime(&raw mut time) };
    // It counts in steps of 100 ns.
    Duration::from_nanos_u128(u128::from(time).saturating_mul(100))
}
