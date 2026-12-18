//! The one Tasklumen of a Windows session: to become it, to find it, and to talk to it.

mod entry;
mod pipe;
#[cfg(test)]
mod tests;

use super::error::{Result, WinError};
use super::event::Event;
use super::process::Process;
use super::random;
use super::server::channel::{Channel, Ended};
use super::shell::{open_also_of_others, session_of};
use super::token::Token;
use super::wait::wait_any;
use crate::frame::{FrameError, Side, encode};
use crate::ids::{Nonce, ProcId};
use crate::instance::{AppReply, AppRequest, InstanceInfo};
use crate::names::{object, window_class};
use crate::page::PageRef;
use crate::version::AppVersion;
use entry::{Entry, Section};
use pipe::Server;
use std::fmt;
use std::os::windows::io::AsHandle;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ENDSESSION_CLOSEAPP, FindWindowExW, GetWindowThreadProcessId,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_ENDSESSION, WM_QUERYENDSESSION,
};
use windows::core::PCWSTR;

/// How long a running instance may take to answer when the user wants to see it.
const ANSWER: Duration = Duration::from_secs(2);
/// How long it may take until its window is there.
const WINDOW: Duration = Duration::from_secs(5);
/// As long as an instance is younger than this, it may not have its pipe yet.
const YOUNG: Duration = Duration::from_secs(5);
/// How long the entry of one that has ended may stay, because somebody else still looks at it.
const LEFTOVER: Duration = Duration::from_secs(2);
/// Between two looks at something that Windows does not announce.
const PAUSE: Duration = Duration::from_millis(20);

/// This process is the one. No other can become it until this is dropped or the process ends.
#[derive(Debug)]
pub struct Instance {
    /// Answers until it is dropped.
    server: Option<Server>,
    info: InstanceInfo,
    /// Whoever can open the pipe is this user or an administrator.
    access: String,
    /// As long as this is open, nobody else can become the one.
    _section: Section,
}

/// Becomes the one Tasklumen of this Windows session. `None`: there is one already, so see
/// [`hand_over`].
pub fn claim(version: &AppVersion) -> Result<Option<Instance>> {
    claim_at(object::INSTANCE, version)
}

/// With another name for the entry, so that a test never meets the Tasklumen of the user.
#[doc(hidden)]
pub fn claim_at(name: &str, version: &AppVersion) -> Result<Option<Instance>> {
    let user = Token::of_this_process()?.facts()?.user;
    let info = InstanceInfo {
        version: version.clone(),
        process: Process::current()?.id()?,
        suffix: random::nonce()?,
    };
    let section = Section::create(name, &super::sd::instance_section(&user), &info)?;
    Ok(section.map(|section| Instance {
        server: None,
        info,
        access: super::sd::instance_pipe(&user),
        _section: section,
    }))
}

impl Instance {
    /// Opens the pipe, and from now on answers on a thread of its own. Once only.
    ///
    /// `answer` gets one request after the other. [`AppRequest::Show`] goes to the thread of the
    /// window. If that does not take it in time, the answer is `None`, and then the other side
    /// knows that this program hangs.
    pub fn serve(
        &mut self,
        answer: impl FnMut(AppRequest) -> Option<AppReply> + Send + 'static,
    ) -> Result<()> {
        let server = Server::start(&self.info.pipe_name(), &self.access, answer)?;
        self.server = Some(server);
        Ok(())
    }
}

#[derive(Debug)]
pub enum Found {
    Nobody,
    Running(Running),
    /// It belongs to another account in this Windows session, or somebody holds the entry of one
    /// that has ended. Nobody can talk to it, and nobody can take its place.
    Unreachable,
}

/// The Tasklumen that is running in this Windows session, from whatever folder.
#[derive(Debug)]
pub struct Running {
    /// What it says about itself.
    pub info: InstanceInfo,
    /// Its process. The number and the start time in `info` are right.
    pub process: Process,
}

/// Looks for the one Tasklumen of this Windows session. Takes up to 2 seconds if one has just
/// ended.
pub fn find() -> Result<Found> {
    find_at(object::INSTANCE)
}

#[doc(hidden)]
pub fn find_at(name: &str) -> Result<Found> {
    let until = after(LEFTOVER);
    loop {
        match entry::read(name)? {
            Entry::None => return Ok(Found::Nobody),
            Entry::Refused => return Ok(Found::Unreachable),
            Entry::Unfinished => {}
            Entry::Of(info) => {
                if let Some(process) = process_of(&info)? {
                    return Ok(Found::Running(Running { info, process }));
                }
            }
        }
        if Instant::now() >= until {
            return Ok(Found::Unreachable);
        }
        thread::sleep(PAUSE);
    }
}

/// `None`: it has ended, or the entry names a process that cannot be it.
fn process_of(info: &InstanceInfo) -> Result<Option<Process>> {
    let open = || Process::open(info.process.pid, PROCESS_ACCESS_RIGHTS(0));
    let process = match open_also_of_others(open) {
        // There is no process with this number.
        Err(error) if error.is(ERROR_INVALID_PARAMETER) => return Ok(None),
        process => process?,
    };
    let is_it = process.id()? == info.process
        && process.is_running()?
        && process.session()? == session_of(std::process::id())?;
    Ok(is_it.then_some(process))
}

impl Running {
    /// Asks and waits for the answer, all in this time. One that has only just started may not
    /// have its pipe yet, and then this waits longer, until it is 5 seconds old.
    pub fn ask(
        &self,
        request: &AppRequest,
        timeout: Duration,
    ) -> std::result::Result<AppReply, AskError> {
        let young = YOUNG.saturating_sub(age(self.info.process));
        let begin = after(Duration::ZERO);
        let pipe = self.connect(after(timeout.max(young)))?;
        // After it was too young, the time for the answer begins only now.
        let begin = if young.is_zero() {
            begin
        } else {
            after(Duration::ZERO)
        };
        let until = begin.checked_add(timeout).unwrap_or(begin);

        let mut channel = Channel::new(&pipe, Side::Client)?;
        match self.exchange(&mut channel, request, until) {
            // If it ends, its pipe goes a moment before it does.
            Err(AskError::TimedOut) if self.process.wait(Some(rest(until)))? => {
                Err(AskError::Ended)
            }
            result => result,
        }
    }

    fn connect(&self, until: Instant) -> std::result::Result<super::server::Pipe, AskError> {
        loop {
            if let Some(pipe) = pipe::open(&self.info.pipe_name(), self.info.process.pid)? {
                return Ok(pipe);
            }
            if self.process.wait(Some(PAUSE.min(rest(until))))? {
                return Err(AskError::Ended);
            }
            if rest(until).is_zero() {
                return Err(AskError::TimedOut);
            }
        }
    }

    fn exchange(
        &self,
        channel: &mut Channel,
        request: &AppRequest,
        until: Instant,
    ) -> std::result::Result<AppReply, AskError> {
        const NUMBER: u32 = 1;
        channel.send(encode(NUMBER, request)?)?;
        loop {
            if let Some(frame) = channel.receive()? {
                if frame.seq != NUMBER {
                    return Err(FrameError::Sequence.into());
                }
                return Ok(frame.read()?);
            }
            let objects = [channel.readable(), self.process.as_handle()];
            match wait_any(&objects, Some(rest(until)))? {
                Some(0) => {}
                Some(_) => return Err(AskError::Ended),
                None => return Err(AskError::TimedOut),
            }
        }
    }

    /// Asks it to show its window, and waits until it is there, until this moment at most. With
    /// `ready` somebody else waits for the window.
    #[doc(hidden)]
    pub fn show(
        &self,
        page: Option<PageRef>,
        ready: Option<Nonce>,
        until: Instant,
    ) -> Result<Handover> {
        let (nonce, event) = match ready {
            Some(nonce) => (nonce, None),
            None => {
                let nonce = random::nonce()?;
                (nonce, Some(Event::create(&object::ready(nonce))?.event))
            }
        };
        // It may bring its window to the front if we may. If not, the user finds it in the taskbar.
        // SAFETY: the call has no conditions.
        let _ = unsafe { AllowSetForegroundWindow(self.info.process.pid) };
        let show = AppRequest::Show {
            page,
            ready: Some(nonce),
        };
        match self.ask(&show, ANSWER) {
            Ok(AppReply::Shown) => {}
            Ok(_) | Err(AskError::TimedOut | AskError::NotTheInstance | AskError::Protocol(_)) => {
                return Ok(Handover::NoWindow);
            }
            Err(AskError::Ended) => return Ok(Handover::Gone),
            Err(AskError::Windows(error)) => return Err(error),
        }
        let Some(event) = event else {
            return Ok(Handover::Done);
        };
        let objects = [event.as_handle(), self.process.as_handle()];
        Ok(match wait_any(&objects, Some(rest(until)))? {
            Some(0) => Handover::Done,
            Some(_) => Handover::Gone,
            None => Handover::NoWindow,
        })
    }

    /// Asks it to save and to end, with the messages that Windows sends when a user signs out.
    /// Returns whether it has ended in this time. It is never ended by force.
    pub fn close(&self, timeout: Duration) -> Result<bool> {
        let until = after(timeout);
        // One that has only just started may not have its window yet.
        let window = loop {
            if let Some(window) = self.window() {
                break window;
            }
            if self.process.wait(Some(PAUSE.min(rest(until))))? {
                return Ok(true);
            }
            if rest(until).is_zero() {
                return Ok(false);
            }
        };
        if say(window, WM_QUERYENDSESSION, 0, until) == Some(0) {
            return Ok(false);
        }
        say(window, WM_ENDSESSION, 1, until);
        self.process.wait(Some(rest(until)))
    }

    /// The one that gets these messages. It is always there and never visible.
    fn window(&self) -> Option<HWND> {
        let class = super::wide::Wide::new(window_class::NOTIFY).ok()?;
        let mut last = None;
        loop {
            // SAFETY: the name of the class ends with a 0. If the last window has gone since, the
            // call fails and no more.
            let window =
                unsafe { FindWindowExW(None, last, class.pcwstr(), PCWSTR::null()) }.ok()?;
            let mut pid = 0;
            // SAFETY: the number outlives the call, and the window may have gone, as above.
            unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
            if pid == self.info.process.pid {
                return Some(window);
            }
            last = Some(window);
        }
    }
}

/// Sends one of the two messages that Windows sends to a program that has to end. Returns the
/// answer, or `None` if there was none in time.
fn say(window: HWND, message: u32, wparam: usize, until: Instant) -> Option<usize> {
    let time = u32::try_from(rest(until).as_millis()).unwrap_or(u32::MAX);
    let mut answer = 0;
    // SAFETY: neither of the messages carries a pointer, and the answer outlives the call.
    let result = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            WPARAM(wparam),
            LPARAM(ENDSESSION_CLOSEAPP as isize),
            SMTO_ABORTIFHUNG,
            // 0 would mean no time at all, also for a program that answers at once.
            time.max(1),
            Some(&raw mut answer),
        )
    };
    (result.0 != 0).then_some(answer)
}

/// Why a running Tasklumen gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskError {
    /// No answer in time: it hangs.
    TimedOut,
    /// It has ended.
    Ended,
    /// Another process has the pipe. It has got nothing from us.
    NotTheInstance,
    /// It sent what we do not understand.
    Protocol(FrameError),
    Windows(WinError),
}

impl From<WinError> for AskError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl From<FrameError> for AskError {
    fn from(error: FrameError) -> Self {
        Self::Protocol(error)
    }
}

impl From<Ended> for AskError {
    fn from(ended: Ended) -> Self {
        match ended {
            // It closes the pipe without an answer if its window does not react.
            Ended::Closed => Self::TimedOut,
            Ended::Protocol(error) => Self::Protocol(error),
            Ended::Windows(error) => Self::Windows(error),
        }
    }
}

/// For `tl doctor` and for the result of setup.
impl fmt::Display for AskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut => f.write_str("Tasklumen did not answer in time"),
            Self::Ended => f.write_str("Tasklumen has ended"),
            Self::NotTheInstance => f.write_str("the pipe does not belong to Tasklumen"),
            Self::Protocol(error) => write!(f, "Tasklumen sent something unknown: {error:?}"),
            Self::Windows(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AskError {}

/// What became of a second start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// The running Tasklumen shows its window, or will do it at once and tell the launcher, which
    /// waits for that. The program ends with [`crate::names::exit::OK`].
    Done,
    /// The running one hangs, does not draw, or nobody can talk to it. The program opens Windows
    /// Task Manager and ends with [`crate::names::exit::OPENED_WINDOWS_TASK_MANAGER`].
    NoWindow,
    /// It has ended meanwhile, so [`claim`] can be tried again.
    Gone,
}

/// Asks the running Tasklumen to show its window, and waits until it is there, 5 seconds at most.
///
/// `ready` is the event for which a launcher waits. With it, this is done as soon as the running
/// one has accepted the request. A start that only wants the icon in the tray does not call this.
pub fn hand_over(page: Option<PageRef>, ready: Option<Nonce>) -> Result<Handover> {
    hand_over_at(object::INSTANCE, page, ready)
}

#[doc(hidden)]
pub fn hand_over_at(name: &str, page: Option<PageRef>, ready: Option<Nonce>) -> Result<Handover> {
    match find_at(name)? {
        Found::Nobody => Ok(Handover::Gone),
        Found::Unreachable => Ok(Handover::NoWindow),
        Found::Running(running) => running.show(page, ready, after(WINDOW)),
    }
}

/// How long ago a process has started. Zero if the clock of the PC was set back since then.
pub fn age(process: ProcId) -> Duration {
    /// The time of Windows begins in 1601 and not in 1970, and counts in steps of 100 ns.
    const FROM_1601_TO_1970: Duration = Duration::from_secs(11_644_473_600);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .saturating_add(FROM_1601_TO_1970);
    let start = Duration::from_nanos_u128(u128::from(process.start).saturating_mul(100));
    now.saturating_sub(start)
}

/// The moment that is so far away from now.
fn after(time: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(time).unwrap_or(now)
}

fn rest(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}
