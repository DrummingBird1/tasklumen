//! Both ends of the pipe of a running Tasklumen.

use super::AskError;
use crate::frame::{Side, encode};
use crate::instance::{AppReply, AppRequest};
use crate::win::error::{Context, Result, WinError};
use crate::win::event::Event;
use crate::win::handle::{own, raw};
use crate::win::sd::PIPE_CLIENT_ACCESS;
use crate::win::server::channel::{Channel, Ended};
use crate::win::server::{Listener, Pipe, Waiting};
use crate::win::shell::session_of;
use crate::win::wait::wait_any;
use crate::win::wide::Wide;
use std::os::windows::io::{AsHandle, BorrowedHandle};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_PIPE_BUSY};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;

/// How long a client may say nothing while others wait.
const SILENCE: Duration = Duration::from_secs(1);

/// The thread that answers. It ends soon after this is dropped.
#[derive(Debug)]
pub(super) struct Server {
    /// Nobody waits for the thread. It may be waiting for the very thread that drops this.
    stop: Arc<Event>,
}

impl Server {
    /// Returns when the pipe is there.
    pub(super) fn start(
        name: &str,
        access: &str,
        mut answer: impl FnMut(AppRequest) -> Option<AppReply> + Send + 'static,
    ) -> Result<Self> {
        let what = "open the pipe of the app";
        let stop = Arc::new(Event::unnamed()?);
        let (name, access, stopped) = (name.to_owned(), access.to_owned(), stop.clone());
        let (tell, told) = mpsc::channel();
        let act = move || {
            // On this thread, because what a thread has begun on a pipe ends with it.
            let begun = Listener::new(&name, &access)
                .and_then(|mut listener| listener.listen().map(|first| (listener, first)));
            match begun {
                Ok((listener, first)) => {
                    let _ = tell.send(Ok(()));
                    run(listener, first, &stopped, &mut answer);
                }
                Err(error) => _ = tell.send(Err(error)),
            }
        };
        let thread = thread::Builder::new().name("instance".to_owned());
        thread.spawn(act).context(what)?;
        told.recv()
            .unwrap_or(Err(WinError::new(what, ERROR_INVALID_FUNCTION)))?;
        Ok(Self { stop })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.set();
    }
}

fn run(
    mut listener: Listener,
    first: Waiting,
    stop: &Event,
    answer: &mut impl FnMut(AppRequest) -> Option<AppReply>,
) {
    let mut next = Some(first);
    loop {
        let Some(waiting) = next.take() else {
            // Windows had no memory for another end of the pipe. Perhaps it has some later.
            if stop.wait(SILENCE).unwrap_or(true) {
                return;
            }
            next = listener.listen().ok();
            continue;
        };
        if !matches!(wait(stop, waiting.as_handle(), None), Ok(true)) {
            return;
        }
        let client = waiting.accept();
        // So that the next client finds an end while this one is served.
        next = listener.listen().ok();
        if let Ok(client) = client {
            // Whatever is wrong with this one, the next one gets an answer.
            let _ = serve(&client, stop, answer);
        }
    }
}

/// Whether it is signalled before the time is over and before `stop`.
fn wait(stop: &Event, object: BorrowedHandle<'_>, time: Option<Duration>) -> Result<bool> {
    Ok(wait_any(&[stop.as_handle(), object], time)? == Some(1))
}

/// Answers one client until it goes or says nothing.
fn serve(
    client: &Pipe,
    stop: &Event,
    answer: &mut impl FnMut(AppRequest) -> Option<AppReply>,
) -> std::result::Result<(), Ended> {
    let mut channel = Channel::new(client, Side::Server)?;
    loop {
        let Some(frame) = channel.receive()? else {
            if wait(stop, channel.readable(), Some(SILENCE))? {
                continue;
            }
            return Ok(());
        };
        // Without an answer the pipe closes, and that says enough.
        let Some(reply) = answer(frame.read()?) else {
            return Ok(());
        };
        channel.send(encode(frame.seq, &reply)?)?;
        while channel.is_sending()? {
            if !wait(stop, channel.sent(), Some(SILENCE))? {
                return Ok(());
            }
        }
    }
}

/// Opens the pipe of the process `owner`. `None`: it is not there yet, or all its ends are taken.
///
/// Any program can create a pipe with any name. So this looks who has it before anything is sent,
/// and the other side can see who we are but cannot act for us.
pub(super) fn open(name: &str, owner: u32) -> std::result::Result<Option<Pipe>, AskError> {
    let what = "open the pipe of the running Tasklumen";
    let name = Wide::new(name)?;
    // SAFETY: the name ends with a 0.
    let pipe = unsafe {
        CreateFileW(
            name.pcwstr(),
            PIPE_CLIENT_ACCESS,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            None,
        )
    };
    let pipe = match pipe.context(what) {
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        Ok(pipe) => Pipe::from_handle(unsafe { own(pipe, what) }?),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) || error.is(ERROR_PIPE_BUSY) => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let mut pid = 0;
    // SAFETY: the pipe is open during the call, and the number outlives it.
    unsafe { GetNamedPipeServerProcessId(raw(&pipe), &raw mut pid) }.context(what)?;
    if pid != owner || session_of(pid)? != session_of(std::process::id())? {
        return Err(AskError::NotTheInstance);
    }
    Ok(Some(pipe))
}
