//! The way to the service: find it, start it, open its pipe, and make sure that it really is the
//! service.

mod service;
#[cfg(test)]
mod tests;

use super::error::{Context, Result as WinResult, WinError};
use super::event;
use super::handle::{own, raw};
use super::install::Install;
use super::process::Process;
use super::registry::{Hive, Registry};
use super::sd::{self, PIPE_CLIENT_ACCESS};
use super::server::Pipe;
use super::server::channel::{Channel, Ended};
use super::sid::Sid;
use super::wait::wait_any;
use super::wide::Wide;
use crate::bounded::BStr;
use crate::frame::{Frame, FrameError, Kind, Side, encode};
use crate::ids::GrantRequestId;
use crate::msg::{self, GrantState, Hello, PROTO, Reply, Request, Role};
use crate::names::{self, arg, file, registry};
use crate::version::AppVersion;
use service::Service;
use std::collections::VecDeque;
use std::fmt;
use std::os::windows::io::AsHandle;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_PIPE_BUSY, HWND};
use windows::Win32::Security::Authorization::SE_KERNEL_OBJECT;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};

/// How long to wait after an error before the next try: the first, the second, and every later
/// one.
pub const RETRY_AFTER: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

/// How long the service may take until it runs.
const START: Duration = Duration::from_secs(3);
/// How long to wait for an end of the pipe that nobody uses.
const FREE_END: Duration = Duration::from_secs(2);
/// How long the service may take to say who it is.
const HELLO: Duration = Duration::from_secs(5);
/// Between two looks at something that Windows does not announce.
const PAUSE: Duration = Duration::from_millis(20);

/// A connection to the service. An approval by an administrator belongs to it and ends with it.
///
/// [`Client::connect`] can take some seconds, so this is nothing for a thread that has a window.
#[derive(Debug)]
pub struct Client {
    channel: Channel,
    /// The number of the last request.
    seq: u32,
    service_version: String,
    grant: GrantState,
    /// Events that came while somebody waited for an answer.
    kept: VecDeque<msg::Event>,
    /// Why the connection is of no use any more.
    broken: Option<ClientError>,
}

impl Client {
    /// Starts the service if needed, and says hello. Nothing is sent to anybody else than the
    /// service: the pipe must belong to SYSTEM and to the process that Windows names for the
    /// service. It can see who we are, but cannot act for us.
    ///
    /// Setup says that it is [`Role::Cli`].
    pub fn connect(role: Role) -> Result<Self, ClientError> {
        let service = Service::to_start(names::service::NAME)?.ok_or(ClientError::NotInstalled)?;
        let until = Deadline::after(START);
        loop {
            let process = service.run(until)?;
            let pipe = match published(&Hive::machine())? {
                Some(name) => open_checked(&name, &Sid::SYSTEM, process),
                None => Ok(None),
            };
            match pipe {
                Ok(Some(pipe)) => return Self::hello(&pipe, role),
                // It stops by itself when nobody needs it, and that may have been now.
                Ok(None) => {}
                // It has stopped and started since we asked for its process.
                Err(ClientError::NotTheService) if service.process()? != Some(process) => {}
                Err(error) => return Err(error),
            }
            if until.is_over() {
                let what = "find the pipe of the service";
                let error = WinError::new(what, ERROR_FILE_NOT_FOUND);
                return Err(ClientError::NotStarted(error));
            }
            thread::sleep(PAUSE);
        }
    }

    /// For tests that have a service of their own: its pipe, who owns it, and its process.
    #[cfg(any(test, feature = "test-support"))]
    pub fn connect_to(
        name: &str,
        owner: &Sid,
        process: u32,
        role: Role,
    ) -> Result<Self, ClientError> {
        let missing = WinError::new("find the pipe of the test", ERROR_FILE_NOT_FOUND);
        let pipe = open_checked(name, owner, process)?.ok_or(missing)?;
        Self::hello(&pipe, role)
    }

    fn hello(pipe: &Pipe, role: Role) -> Result<Self, ClientError> {
        let mut client = Self {
            channel: Channel::new(pipe, Side::Client)?,
            seq: 0,
            service_version: String::new(),
            grant: GrantState::None,
            kept: VecDeque::new(),
            broken: None,
        };
        let hello = Request::Hello(Hello {
            proto: PROTO,
            role,
            app_version: own_version()?,
        });
        match client.request(&hello, HELLO) {
            Ok(Reply::Hello {
                proto: PROTO,
                service_version,
                grant,
            }) => {
                client.service_version = service_version.as_str().to_owned();
                client.grant = grant;
                Ok(client)
            }
            Ok(Reply::Hello { proto: need, .. }) => {
                Err(ClientError::Service(msg::Error::VersionMismatch { need }))
            }
            Ok(_) => Err(ClientError::Protocol(FrameError::Payload)),
            // This user has as many connections as one user can have.
            Err(ClientError::Service(msg::Error::Busy)) => Err(ClientError::Busy),
            Err(error) => Err(error),
        }
    }

    /// What the service said about itself when it answered.
    pub fn service_version(&self) -> &str {
        &self.service_version
    }

    /// The newest that the service has said about the approval.
    pub fn grant(&self) -> GrantState {
        self.grant
    }

    /// Asks and waits for the answer. Events that come meanwhile are kept for
    /// [`Client::next_event`]. An answer [`Reply::Err`] is returned as [`ClientError::Service`].
    pub fn request(&mut self, request: &Request, timeout: Duration) -> Result<Reply, ClientError> {
        let reply = self.ask(request, Deadline::after(timeout));
        self.usable(reply)
    }

    fn ask(&mut self, request: &Request, until: Deadline) -> Result<Reply, ClientError> {
        self.check()?;
        let next = self.seq.checked_add(1).ok_or(FrameError::Sequence)?;
        let frame = encode(next, request)?;
        // The request before has been answered, so it has arrived. Windows may say so a little
        // later.
        while self.channel.is_sending()? {
            until.wait_for(self.channel.sent())?;
        }
        self.channel.send(frame)?;
        self.seq = next;
        loop {
            let Some(frame) = self.channel.receive()? else {
                until.wait_for(self.channel.readable())?;
                continue;
            };
            match frame.kind {
                Kind::Reply if frame.seq == next => return self.answer(request, &frame),
                Kind::Event => {
                    let event = self.event(&frame)?;
                    if let msg::Event::Sample(_) = event {
                        // The counters only rise, so the newest sample says everything.
                        self.kept.retain(|kept| !is_sample(kept));
                    }
                    self.kept.push_back(event);
                }
                _ => return Err(FrameError::Sequence.into()),
            }
        }
    }

    fn answer(&mut self, request: &Request, frame: &Frame) -> Result<Reply, ClientError> {
        let reply = frame.read()?;
        match (request, &reply) {
            (_, Reply::Err(error)) => return Err(ClientError::Service(*error)),
            (_, Reply::Grant(state)) => self.grant = *state,
            (_, Reply::GrantPending { .. }) => self.grant = GrantState::Pending,
            (Request::DropGrant, Reply::Ok) => self.grant = GrantState::None,
            // The counters of the subscription before have another beginning.
            (Request::Subscribe { .. } | Request::Unsubscribe, Reply::Ok) => {
                self.kept.retain(|kept| !is_sample(kept));
            }
            _ => {}
        }
        Ok(reply)
    }

    /// Waits for what the service sends by itself. `None`: the time is over, or somebody has set
    /// `wake`, for example because there is something to ask. Without a time it waits until the
    /// service closes the connection, and that is [`ClientError::Closed`].
    pub fn next_event(
        &mut self,
        timeout: Option<Duration>,
        wake: Option<&event::Event>,
    ) -> Result<Option<msg::Event>, ClientError> {
        let event = self.listen(timeout.map(Deadline::after), wake);
        self.usable(event)
    }

    fn listen(
        &mut self,
        until: Option<Deadline>,
        wake: Option<&event::Event>,
    ) -> Result<Option<msg::Event>, ClientError> {
        self.check()?;
        if let Some(event) = self.kept.pop_front() {
            return Ok(Some(event));
        }
        loop {
            if let Some(frame) = self.channel.receive()? {
                return self.event(&frame).map(Some);
            }
            let mut objects = vec![self.channel.readable()];
            objects.extend(wake.map(AsHandle::as_handle));
            if wait_any(&objects, until.map(Deadline::left))? != Some(0) {
                return Ok(None);
            }
        }
    }

    fn event(&mut self, frame: &Frame) -> Result<msg::Event, ClientError> {
        let event = frame.read()?;
        if let msg::Event::GrantChanged(state) = event {
            self.grant = state;
        }
        Ok(event)
    }

    fn check(&self) -> Result<(), ClientError> {
        self.broken.map_or(Ok(()), Err)
    }

    /// After an error nobody knows any more which answer belongs to which request.
    fn usable<T>(&mut self, result: Result<T, ClientError>) -> Result<T, ClientError> {
        match result {
            Err(ClientError::Service(_)) | Ok(_) => {}
            Err(error) => self.broken = Some(error),
        }
        result
    }
}

fn is_sample(event: &msg::Event) -> bool {
    matches!(event, msg::Event::Sample(_) | msg::Event::Dropped { .. })
}

fn own_version() -> WinResult<BStr<32>> {
    let wrong = WinError::new("read our own version", ERROR_INVALID_DATA);
    let version = AppVersion::this().map_err(|_| wrong)?;
    BStr::new(version.as_str()).map_err(|_| wrong)
}

/// The name that the service has written down when it started. `None`: none, or one that cannot be
/// right.
fn published(machine: &impl Registry) -> WinResult<Option<String>> {
    let name = machine.text(registry::SERVICE, registry::PIPE_NAME)?;
    Ok(name.filter(|name| names::pipe::is_service(name)))
}

/// Opens the pipe and makes sure whose it is, before anything is written. `None`: there is no pipe
/// with this name.
fn open_checked(name: &str, owner: &Sid, process: u32) -> Result<Option<Pipe>, ClientError> {
    let Some(pipe) = open_when_free(name)? else {
        return Ok(None);
    };
    // The owner is the strong one of the two: a normal user cannot give something to SYSTEM.
    if sd::owner(&pipe, SE_KERNEL_OBJECT)? != *owner || server_process(&pipe)? != process {
        return Err(ClientError::NotTheService);
    }
    Ok(Some(pipe))
}

fn open_when_free(name: &str) -> Result<Option<Pipe>, ClientError> {
    let until = Deadline::after(FREE_END);
    let wide = Wide::new(name)?;
    loop {
        // The other side may find out who we are, but not act for us.
        match open(name, SECURITY_IDENTIFICATION) {
            Ok(pipe) => return Ok(Some(pipe)),
            Err(error) if error.is(ERROR_FILE_NOT_FOUND) => return Ok(None),
            Err(error) if error.is(ERROR_PIPE_BUSY) => {}
            Err(error) => return Err(error.into()),
        }
        let left = u32::try_from(until.left().as_millis()).unwrap_or(u32::MAX);
        // For Windows, 0 would mean another time.
        if left == 0 {
            return Err(ClientError::Busy);
        }
        // SAFETY: the name ends with a 0.
        if !unsafe { WaitNamedPipeW(wide.pcwstr(), left) }.as_bool() {
            thread::sleep(PAUSE);
        }
    }
}

/// `level` is what the other side may do with our identity.
pub(super) fn open(name: &str, level: FILE_FLAGS_AND_ATTRIBUTES) -> WinResult<Pipe> {
    let what = "open the pipe of the service";
    let name = Wide::new(name)?;
    // SAFETY: the name ends with a 0.
    let pipe = unsafe {
        CreateFileW(
            name.pcwstr(),
            PIPE_CLIENT_ACCESS,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | level | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    unsafe { own(pipe, what) }.map(Pipe::from_handle)
}

fn server_process(pipe: &Pipe) -> WinResult<u32> {
    let mut process = 0;
    // SAFETY: the pipe is open during the call, and the number outlives it.
    unsafe { GetNamedPipeServerProcessId(raw(pipe), &raw mut process) }
        .context("read whose pipe it is")?;
    Ok(process)
}

/// Starts the small program that approves `request`, so Windows asks for an administrator. Returns
/// when he has answered: `false` if he has said no.
///
/// The approval itself comes to the [`Client`] that has asked for it, as an event. `window` is the
/// one that the question belongs to. Without it Windows may ask behind other windows.
pub fn ask_for_approval(request: GrantRequestId, window: Option<HWND>) -> Result<bool, WinError> {
    let program = approver(&Install::of_this_pc()?)?;
    let arguments = [arg::APPROVE, &request.to_string()];
    let started = Process::start_as_administrator(&program, &arguments, window)?;
    Ok(started.is_some())
}

/// The program of the version that we belong to ourselves. The service gives no approval to a
/// program from anywhere else.
fn approver(install: &Install) -> WinResult<std::path::PathBuf> {
    let what = "find the program that approves";
    let this = std::env::current_exe().context(what)?;
    let version = install
        .version_of(&this, &[file::APP, file::CLI])
        .ok_or(WinError::new(what, ERROR_FILE_NOT_FOUND))?;
    Ok(install.version_folder(&version).join(file::ELEVATE))
}

/// A moment after which we do not wait any longer.
#[derive(Clone, Copy, Debug)]
struct Deadline(Option<Instant>);

impl Deadline {
    /// A time that is too long for the clock never ends.
    fn after(time: Duration) -> Self {
        Self(Instant::now().checked_add(time))
    }

    fn left(self) -> Duration {
        self.0.map_or(Duration::MAX, |until| {
            until.saturating_duration_since(Instant::now())
        })
    }

    fn is_over(self) -> bool {
        self.left().is_zero()
    }

    fn wait_for(self, object: std::os::windows::io::BorrowedHandle<'_>) -> Result<(), ClientError> {
        match wait_any(&[object], Some(self.left()))? {
            Some(_) => Ok(()),
            None => Err(ClientError::TimedOut),
        }
    }
}

/// After each of these except [`ClientError::Service`] the connection is of no use any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientError {
    /// This PC does not have the service. That is no failure: Tasklumen works without it.
    NotInstalled,
    /// Windows did not start it, or it was not ready in time.
    NotStarted(WinError),
    /// All places were taken the whole time.
    Busy,
    /// Somebody else has the pipe. He has got nothing from us.
    NotTheService,
    /// The service has answered, but with an error.
    Service(msg::Error),
    /// No answer in time.
    TimedOut,
    /// The service has ended the connection.
    Closed,
    /// The service sent what we do not understand.
    Protocol(FrameError),
    Windows(WinError),
}

impl From<WinError> for ClientError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl From<FrameError> for ClientError {
    fn from(error: FrameError) -> Self {
        Self::Protocol(error)
    }
}

impl From<Ended> for ClientError {
    fn from(ended: Ended) -> Self {
        match ended {
            Ended::Closed => Self::Closed,
            Ended::Protocol(error) => Self::Protocol(error),
            Ended::Windows(error) => Self::Windows(error),
        }
    }
}

/// For the log and for `tl doctor`. The app has its own words in the language of the user.
impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("the service is not installed"),
            Self::NotStarted(error) => write!(f, "the service did not start: {error}"),
            Self::Busy => f.write_str("the service is busy"),
            Self::NotTheService => f.write_str("the pipe does not belong to the service"),
            Self::Service(error) => write!(f, "the service answered: {error:?}"),
            Self::TimedOut => f.write_str("the service did not answer in time"),
            Self::Closed => f.write_str("the service ended the connection"),
            Self::Protocol(error) => write!(f, "the service sent something unknown: {error:?}"),
            Self::Windows(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ClientError {}
