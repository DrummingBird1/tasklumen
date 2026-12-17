//! Asks a web server for one file.
//!
//! WinHTTP uses the proxy and the certificates that are set up on this PC. A request says what is
//! wanted and nothing about who wants it: the name of the program is always the same, cookies are
//! off, and no server and no proxy gets a password, however it asks.

use super::FetchError;
use crate::UpdateError;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};
use std::{ptr, result, thread};
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_CONNECTION_ERROR, ERROR_WINHTTP_HEADER_NOT_FOUND, ERROR_WINHTTP_INVALID_URL,
    ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
    WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_REFRESH,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::{PCWSTR, w};

const WHAT: &str = "download a file";

/// The same for every version and every PC.
const AGENT: PCWSTR = w!("Tasklumen");

/// How long each of these may take: to find the address of a server, to connect, and to send.
const CONNECT: i32 = 15_000;

/// How long a server may be silent.
const SILENCE: i32 = 30_000;

/// GitHub sends us to another server once.
const MAX_REDIRECTS: u32 = 5;

/// The bytes that are read at once.
const CHUNK: usize = 64 * 1024;

/// How often the user can stop a download in which nothing happens.
const TICK: Duration = Duration::from_millis(100);

/// Part after part of the file. An empty one is the end.
type Part = result::Result<Vec<u8>, FetchError>;

/// Reads a file into memory: at most `limit` bytes in at most `time`. `progress` gets the bytes so
/// far and returns whether to go on.
///
/// A thread of its own talks to the server, because no call that waits for a server can be stopped.
/// Nobody waits for that thread after an error. It ends with its present call, at the latest when
/// the server has been silent for too long.
pub(super) fn get(
    url: &str,
    limit: usize,
    time: Duration,
    progress: &mut dyn FnMut(usize) -> bool,
) -> result::Result<Vec<u8>, FetchError> {
    let invalid = WinError::new(WHAT, WIN32_ERROR(ERROR_WINHTTP_INVALID_URL));
    let url = Url::parse(url).ok_or(invalid)?;
    let (sender, parts) = sync_channel(4);
    thread::Builder::new()
        .name("download".to_owned())
        .spawn(move || {
            if let Err(error) = ask(&url, limit, &sender) {
                // Nobody listens any more if the user has stopped the download.
                let _ = sender.send(Err(error));
            }
        })
        .context(WHAT)?;
    collect(&parts, time, progress)
}

fn collect(
    parts: &Receiver<Part>,
    time: Duration,
    progress: &mut dyn FnMut(usize) -> bool,
) -> result::Result<Vec<u8>, FetchError> {
    let started = Instant::now();
    let mut file = Vec::new();
    loop {
        match parts.recv_timeout(TICK) {
            Ok(part) => {
                let part = part?;
                if part.is_empty() {
                    return Ok(file);
                }
                file.extend(part);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                let error = WIN32_ERROR(ERROR_WINHTTP_CONNECTION_ERROR);
                return Err(WinError::new(WHAT, error).into());
            }
        }
        if !progress(file.len()) {
            return Err(FetchError::Cancelled);
        }
        if started.elapsed() > time {
            return Err(WinError::new(WHAT, WIN32_ERROR(ERROR_WINHTTP_TIMEOUT)).into());
        }
    }
}

/// Where a file is. It reads only the addresses that this program has in it.
struct Url {
    secure: bool,
    host: Wide,
    port: u16,
    path: Wide,
}

impl Url {
    fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let secure = match scheme {
            "https" => true,
            // The server of a test.
            "http" if cfg!(test) => false,
            _ => return None,
        };
        let (host, path) = rest.split_once('/')?;
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (host, 443),
        };
        Some(Self {
            secure,
            host: Wide::new(host).ok()?,
            port,
            path: Wide::new(format!("/{path}")).ok()?,
        })
    }
}

fn ask(url: &Url, limit: usize, parts: &SyncSender<Part>) -> result::Result<(), FetchError> {
    let (proxy, secure) = if url.secure {
        (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE)
    } else {
        (WINHTTP_ACCESS_TYPE_NO_PROXY, Default::default())
    };
    // SAFETY: the name ends with a 0. Without a named proxy both other texts are null.
    let session = unsafe { WinHttpOpen(AGENT, proxy, PCWSTR::null(), PCWSTR::null(), 0) };
    // SAFETY: the handle comes from the call before.
    let session = unsafe { Handle::own(session) }?;
    // SAFETY: the session is open.
    unsafe { WinHttpSetTimeouts(session.0, CONNECT, CONNECT, CONNECT, SILENCE) }.context(WHAT)?;
    // SAFETY: the session is open, and the name ends with a 0.
    let server = unsafe { WinHttpConnect(session.0, url.host.pcwstr(), url.port, 0) };
    // SAFETY: the handle comes from the call before.
    let server = unsafe { Handle::own(server) }?;
    // SAFETY: the handle of the server is open, and both texts end with a 0. Null stands for the
    // usual version, for no address from which we come, and for every type of file.
    let request = unsafe {
        WinHttpOpenRequest(
            server.0,
            w!("GET"),
            url.path.pcwstr(),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            // No proxy may answer with an older file that it has kept.
            WINHTTP_FLAG_REFRESH | secure,
        )
    };
    // SAFETY: the handle comes from the call before.
    let request = unsafe { Handle::own(request) }?;
    for (option, value) in [
        (
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
        ),
        (
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        ),
        (WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS, MAX_REDIRECTS),
    ] {
        request.set(option, value)?;
    }
    // SAFETY: the request is open, and it has neither headers of its own nor a body.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }.context(WHAT)?;
    // SAFETY: the request was sent. The other parameter must be null.
    unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) }.context(WHAT)?;

    let status = request.number(WINHTTP_QUERY_STATUS_CODE)?.unwrap_or(0);
    if status != 200 {
        return Err(FetchError::Server(u16::try_from(status).unwrap_or(0)));
    }
    let length = request.number(WINHTTP_QUERY_CONTENT_LENGTH)?;
    let length = length.map(|length| usize::try_from(length).unwrap_or(usize::MAX));
    if length.is_some_and(|length| length > limit) {
        return Err(UpdateError::TooLarge.into());
    }
    let mut received: usize = 0;
    loop {
        let part = request.read()?;
        let end = part.is_empty();
        received = received.saturating_add(part.len());
        if received > limit {
            return Err(UpdateError::TooLarge.into());
        }
        if end && length.is_some_and(|length| length != received) {
            let error = WIN32_ERROR(ERROR_WINHTTP_CONNECTION_ERROR);
            return Err(WinError::new(WHAT, error).into());
        }
        // It cannot be sent if nobody listens any more.
        if parts.send(Ok(part)).is_err() || end {
            return Ok(());
        }
    }
}

/// A handle of WinHTTP: a session, a server or a request. Every call waits for its result.
struct Handle(*mut c_void);

impl Handle {
    /// # Safety
    ///
    /// The handle must be the result of the last call to Windows on this thread. Null means that it
    /// failed. Otherwise it must belong to nobody else.
    unsafe fn own(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(WinError::last(WHAT));
        }
        Ok(Self(handle))
    }

    fn set(&self, option: u32, value: u32) -> Result<()> {
        /// Windows reads a number from it, so it must lie like one.
        #[repr(align(4))]
        struct Number([u8; 4]);

        let value = Number(value.to_ne_bytes());
        // SAFETY: the handle is open. Every option that we set is a number of four bytes.
        unsafe { WinHttpSetOption(Some(self.0), option, Some(&value.0)) }.context(WHAT)
    }

    /// A line of the answer with a number. `None`: the server has not sent it.
    fn number(&self, line: u32) -> Result<Option<u32>> {
        let mut number = 0_u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the request has its answer. With this flag the function writes a number of four
        // bytes, and both results outlive the call. Null stands for the first such line.
        let result = unsafe {
            WinHttpQueryHeaders(
                self.0,
                line | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut number).cast()),
                &raw mut size,
                ptr::null_mut(),
            )
        };
        match result.context(WHAT) {
            Ok(()) => Ok(Some(number)),
            Err(error) if error.code == ERROR_WINHTTP_HEADER_NOT_FOUND => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The next part of the file. It is empty at the end.
    fn read(&self) -> Result<Vec<u8>> {
        let mut part = vec![0_u8; CHUNK];
        let mut length = 0;
        // SAFETY: the request has its answer. The function gets the length of the buffer and
        // returns only when it has finished writing.
        unsafe {
            WinHttpReadData(
                self.0,
                part.as_mut_ptr().cast(),
                CHUNK as u32,
                &raw mut length,
            )
        }
        .context(WHAT)?;
        part.truncate(length as usize);
        Ok(part)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: `own` received a handle that is ours alone, and it is closed only here. No call
        // that uses it is running, because all of them are on this thread.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

#[cfg(test)]
pub(super) mod tests;
