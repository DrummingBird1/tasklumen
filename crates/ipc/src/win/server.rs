//! The pipe of the service: its ends, and who sits at the other one.

pub mod channel;
mod operation;
#[cfg(test)]
mod tests;

use super::error::{Context, Result, WinError};
use super::handle::{own, raw};
use super::impersonation::Impersonation;
use super::install::Install;
use super::process::Process;
use super::sd::LocalSd;
use super::sid::Sid;
use super::token::{Integrity, Level, Token, TokenFacts};
use super::wide::Wide;
use crate::ids::ProcId;
use crate::version::AppVersion;
use channel::PIPE_BUFFER;
use operation::{Operation, Progress};
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};
use std::path::Path;
use std::sync::Arc;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_IO_INCOMPLETE};
use windows::Win32::Security::{CheckTokenMembership, TOKEN_ACCESS_MASK};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeClientSessionId,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
};
use windows::core::BOOL;

/// The most ends that exist at once, those included that wait for a client.
pub const MAX_INSTANCES: u32 = 64;

/// One end of a pipe, with somebody at the other one. It closes with the last copy. What was sent
/// before can still be read there.
#[derive(Clone, Debug)]
pub struct Pipe(Arc<OwnedHandle>);

impl Pipe {
    /// For both sides: a new end that is ours alone.
    pub(super) fn from_handle(handle: OwnedHandle) -> Self {
        Self(Arc::new(handle))
    }

    /// The Windows session of the client. It says whose share is used up, and never gives a right.
    pub fn client_session(&self) -> Result<u32> {
        let mut session = 0;
        // SAFETY: the pipe is open during the call, and the number outlives it.
        unsafe { GetNamedPipeClientSessionId(raw(self), &raw mut session) }
            .context("read the session of a client")?;
        Ok(session)
    }

    /// Which process has opened the pipe. Only a hint: it may have ended since, or may have passed
    /// the pipe on. [`identify`] finds out whether it can be true.
    pub fn client_process(&self) -> Result<u32> {
        let mut pid = 0;
        // SAFETY: the pipe is open during the call, and the number outlives it.
        unsafe { GetNamedPipeClientProcessId(raw(self), &raw mut pid) }
            .context("read the process of a client")?;
        Ok(pid)
    }
}

impl AsHandle for Pipe {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

/// Creates the ends of one pipe.
#[derive(Debug)]
pub struct Listener {
    name: Wide,
    security: LocalSd,
    /// No end exists yet.
    first: bool,
}

impl Listener {
    /// `sddl` says who may use it. There is no default, because that of Windows lets everybody
    /// read.
    pub fn new(name: &str, sddl: &str) -> Result<Self> {
        Ok(Self {
            name: Wide::new(name)?,
            security: LocalSd::new(sddl)?,
            first: true,
        })
    }

    /// Creates one more end, and waits there for a client. The first one is an error if somebody
    /// else has a pipe with this name.
    pub fn listen(&mut self) -> Result<Waiting> {
        let what = "create an end of the pipe";
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if self.first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: the name ends with a 0, and the security descriptor outlives the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                self.name.pcwstr(),
                mode,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_INSTANCES,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                Some(std::ptr::from_ref(self.security.attributes())),
            )
        };
        if pipe.is_invalid() {
            return Err(WinError::last(what));
        }
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let pipe = Pipe::from_handle(unsafe { own(pipe, what) }?);
        self.first = false;
        let mut connecting = Operation::new(&pipe)?;
        connecting.connect()?;
        Ok(Waiting { connecting, pipe })
    }
}

/// An end that waits for a client. Signalled when somebody has come.
#[derive(Debug)]
pub struct Waiting {
    connecting: Operation,
    pipe: Pipe,
}

impl Waiting {
    /// Only after the signal. Before it, nobody is there, and this is an error.
    pub fn accept(mut self) -> Result<Pipe> {
        match self.connecting.progress()? {
            Progress::Done(_) => Ok(self.pipe),
            Progress::Idle | Progress::Running => {
                Err(WinError::new("accept a client", ERROR_IO_INCOMPLETE))
            }
        }
    }
}

impl AsHandle for Waiting {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.connecting.as_handle()
    }
}

/// Who sits at the other end, as Windows says it. Nothing of this comes from the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub process: ProcId,
    /// Whose rights the sender of the last message has.
    pub token: TokenFacts,
    /// The group of the administrators gives it rights. A normal program of an administrator is in
    /// this group too, but there the group can only take rights away.
    pub is_administrator: bool,
}

impl Peer {
    /// It could do by itself everything that an administrator can do.
    pub fn has_administrator_rights(&self) -> bool {
        self.token.elevated && self.is_administrator && self.token.integrity >= Integrity::HIGH
    }
}

/// Finds out who has sent the last message that was read. `process` is the one that
/// [`Pipe::client_process`] has named, opened directly after that.
///
/// After any error the connection must be closed: then it is not known who is there, or it is
/// somebody whom we do not serve.
pub fn identify(pipe: &Pipe, process: &Process) -> Result<Peer> {
    let token = {
        let _client = Impersonation::of_pipe_client(pipe)?;
        Token::of_this_thread()?
    };
    let sender = token.facts()?;
    let owner = process.token(TOKEN_ACCESS_MASK(0))?.facts()?;
    if !is_served(&sender) || !is_same_sign_in(&sender, &owner) {
        let what = "check who uses the pipe";
        return Err(WinError::new(what, ERROR_ACCESS_DENIED));
    }
    Ok(Peer {
        process: process.id()?,
        token: sender,
        is_administrator: is_member(&token, &Sid::ADMINISTRATORS)?,
    })
}

/// The version of Tasklumen to which the program of a client belongs: it is one of `names`,
/// directly in the folder of a version. `None` also if that cannot be found out.
///
/// The client has chosen the path of his program. It is only opened when its text leads into our
/// own folder: somewhere else it could lead to another PC, which would then see our sign-in.
pub fn version_of_client(
    install: &Install,
    process: &Process,
    names: &[&str],
) -> Option<AppVersion> {
    let image = process.image().ok()?;
    let folder = image.ancestors().nth(2)?;
    let is_ours = |ours: &Path| folder.as_os_str().eq_ignore_ascii_case(ours);
    // Windows names the real place, also if the folder for programs has been moved away and a
    // junction leads there.
    let is_really_ours = || {
        let real = std::fs::canonicalize(install.folder()).ok()?;
        let real = real.to_str()?.strip_prefix(r"\\?\")?;
        Some(is_ours(Path::new(real)))
    };
    if !is_ours(install.folder()) && is_really_ours() != Some(true) {
        return None;
    }
    install.version_of(&image, names)
}

/// The access list of the pipe says the same. This is for the day when somebody changes it.
fn is_served(sender: &TokenFacts) -> bool {
    !sender.app_container
        && sender.integrity >= Integrity::MEDIUM
        && sender.user != Sid::ANONYMOUS
        && sender.level != Level::Anonymous
}

/// Whether the sender can be the process that has opened the pipe. Without this, a false number of
/// a process could bring in the program of somebody else.
fn is_same_sign_in(sender: &TokenFacts, process: &TokenFacts) -> bool {
    (sender.logon, sender.user, sender.session) == (process.logon, process.user, process.session)
}

/// Whether a group counts for the rights of `token`, which must not be that of a process.
fn is_member(token: &Token, group: &Sid) -> Result<bool> {
    let mut answer = BOOL(0);
    // SAFETY: the token is open, and the group and the answer outlive the call.
    unsafe { CheckTokenMembership(Some(raw(token)), group.psid(), &raw mut answer) }
        .context("read the groups of a token")?;
    Ok(answer.as_bool())
}
