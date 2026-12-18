//! Other processes.

use super::{Handle, text, ticks};
use crate::nt::{Block, bytes};
use std::sync::OnceLock;
use tasklumen_core::model::{ProcId, UacVirtualization};
use windows::{
    Win32::{
        Foundation::{
            APPMODEL_ERROR_NO_APPLICATION, APPMODEL_ERROR_NO_PACKAGE, ERROR_INVALID_DATA,
            ERROR_INVALID_PARAMETER, FILETIME, HANDLE, WIN32_ERROR,
        },
        Security::{
            GetTokenInformation, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenElevation, TokenUser,
            TokenVirtualizationAllowed, TokenVirtualizationEnabled,
        },
        Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName},
        System::{
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcess, GetProcessTimes, IsProcessCritical, OpenProcess,
                OpenProcessToken, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    },
    core::{BOOL, PWSTR, Result},
};

/// Another process, opened. As long as it is open, Windows gives its number to no other process,
/// also after it has ended.
#[derive(Debug)]
pub(crate) struct Process(Handle);

impl Process {
    /// Opens the process that has this number now, whichever that is.
    pub(crate) fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self> {
        // SAFETY: no pointer is passed, and the new handle belongs to nobody yet.
        let handle = unsafe { Handle::own(OpenProcess(rights, false, pid)?) };
        Ok(Self(handle))
    }

    /// Opens exactly this process. If its number belongs to another one by now, the error is the
    /// same as if no process had the number.
    pub(crate) fn open_same(id: ProcId, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self> {
        let process = Self::open(id.pid, rights | PROCESS_QUERY_LIMITED_INFORMATION)?;
        if process.start()? == id.start {
            Ok(process)
        } else {
            Err(ERROR_INVALID_PARAMETER.into())
        }
    }

    /// When it was created, as in [`ProcId::start`].
    pub(crate) fn start(&self) -> Result<u64> {
        // SAFETY: the handle is open as long as this call lasts.
        unsafe { start_of(self.raw()) }
    }

    /// Valid only as long as `self` lives.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }

    /// A handle to a process that somebody else has opened.
    pub(crate) fn from_handle(handle: Handle) -> Self {
        Self(handle)
    }

    pub(crate) fn into_handle(self) -> Handle {
        self.0
    }
}

/// Who a process runs as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Account {
    /// The number of the user, as Windows writes it.
    pub(crate) user: Vec<u8>,
    /// It has the rights of an administrator.
    pub(crate) elevated: bool,
}

/// What Windows tells about a process. [`PROCESS_QUERY_LIMITED_INFORMATION`] is enough for all of
/// it.
impl Process {
    pub(crate) fn account(&self) -> Result<Account> {
        // SAFETY: the handle is open as long as this call lasts.
        unsafe { account_of(self.raw()) }
    }

    /// Whether Windows lets an old program believe that it can write into protected folders.
    pub(crate) fn virtualization(&self) -> Result<UacVirtualization> {
        // SAFETY: the handle is open as long as this call lasts.
        let token = unsafe { Token::of(self.raw()) }?;
        Ok(if token.number(TokenVirtualizationAllowed)? == 0 {
            UacVirtualization::NotAllowed
        } else if token.number(TokenVirtualizationEnabled)? == 0 {
            UacVirtualization::Off
        } else {
            UacVirtualization::On
        })
    }

    /// Windows stops when it ends.
    pub(crate) fn is_critical(&self) -> Result<bool> {
        let mut critical = BOOL::default();
        // SAFETY: the handle is open, and Windows writes one value.
        unsafe { IsProcessCritical(self.raw(), &mut critical) }?;
        Ok(critical.as_bool())
    }

    /// The path of its program, as everybody else writes it.
    pub(crate) fn program(&self) -> Result<String> {
        let mut room = vec![0; 32 * 1024];
        let mut length = room.len() as u32;
        // SAFETY: the handle is open. Windows writes no more than `length` units, which are in the
        // room, and one number.
        unsafe {
            QueryFullProcessImageNameW(
                self.raw(),
                PROCESS_NAME_WIN32,
                PWSTR(room.as_mut_ptr()),
                &mut length,
            )
        }?;
        Ok(text(room.get(..length as usize).unwrap_or_default()))
    }

    /// The name of its package without the version. `None`: it has no package.
    pub(crate) fn package(&self) -> Result<Option<String>> {
        // SAFETY: the handle is open. Windows writes no more than the room that it is told.
        self.name(APPMODEL_ERROR_NO_PACKAGE, |length, name| unsafe {
            GetPackageFamilyName(self.raw(), length, Some(name))
        })
    }

    /// The name by which Windows groups its windows on the taskbar. `None`: it has none of its own.
    pub(crate) fn app_id(&self) -> Result<Option<String>> {
        // SAFETY: the handle is open. Windows writes no more than the room that it is told.
        self.name(APPMODEL_ERROR_NO_APPLICATION, |length, name| unsafe {
            GetApplicationUserModelId(self.raw(), length, Some(name))
        })
    }

    fn name(
        &self,
        nothing: WIN32_ERROR,
        ask: impl FnOnce(&mut u32, PWSTR) -> WIN32_ERROR,
    ) -> Result<Option<String>> {
        // Both kinds of names have at most 130 units.
        let mut room = [0; 512];
        let mut length = room.len() as u32;
        let asked = ask(&mut length, PWSTR(room.as_mut_ptr()));
        if asked == nothing {
            return Ok(None);
        }
        asked.ok()?;
        Ok(Some(text(&room)))
    }
}

/// Who this program runs as. It cannot change.
pub(crate) fn own_account() -> Option<&'static Account> {
    static OWN: OnceLock<Option<Account>> = OnceLock::new();
    // SAFETY: this handle always means the calling process. It is never closed.
    OWN.get_or_init(|| unsafe { account_of(GetCurrentProcess()) }.ok())
        .as_ref()
}

/// # Safety
///
/// `process` is an open handle of a process.
unsafe fn account_of(process: HANDLE) -> Result<Account> {
    // SAFETY: the caller promises it.
    let token = unsafe { Token::of(process) }?;
    Ok(Account {
        user: token.user()?,
        elevated: token.number(TokenElevation)? != 0,
    })
}

/// What Windows knows about the rights of a process.
struct Token(Handle);

impl Token {
    /// # Safety
    ///
    /// `process` is an open handle of a process.
    unsafe fn of(process: HANDLE) -> Result<Self> {
        let mut token = HANDLE::default();
        // SAFETY: the caller has the process open. Windows writes one handle, which belongs to
        // nobody yet.
        unsafe {
            OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
            Ok(Self(Handle::own(token)))
        }
    }

    fn user(&self) -> Result<Vec<u8>> {
        // An address, some flags, and then the number of the user, which has at most 68 bytes.
        let mut room = [0_u64; 16];
        self.ask(TokenUser, &mut room, usize::MAX)?;
        let all = Block::new(bytes(&room));
        let user = || -> Option<Vec<u8>> {
            let user = all.rest(all.offset_of(all.u64(0)?)?)?;
            // Its length is in it: 8 bytes, and 4 for each part.
            let length = usize::from(user.u8(1)?).checked_mul(4)?.checked_add(8)?;
            (0..length).map(|place| user.u8(place)).collect()
        };
        user().ok_or_else(|| ERROR_INVALID_DATA.into())
    }

    fn number(&self, class: TOKEN_INFORMATION_CLASS) -> Result<u32> {
        let mut room = [0_u64; 1];
        self.ask(class, &mut room, size_of::<u32>())?;
        Block::new(bytes(&room))
            .u32(0)
            .ok_or_else(|| ERROR_INVALID_DATA.into())
    }

    /// Some answers want exactly their own size.
    fn ask(&self, class: TOKEN_INFORMATION_CLASS, room: &mut [u64], size: usize) -> Result<()> {
        let size = size.min(size_of_val(room)) as u32;
        let mut length = 0;
        // SAFETY: the token is open. Windows writes no more than `size` bytes, which are in the
        // room, and one number.
        unsafe {
            GetTokenInformation(
                self.0.raw(),
                class,
                Some(room.as_mut_ptr().cast()),
                size,
                &mut length,
            )
        }
    }
}

/// This process.
pub(crate) fn own_process() -> Result<ProcId> {
    Ok(ProcId {
        pid: std::process::id(),
        // SAFETY: this handle always means the calling process. It is never closed.
        start: unsafe { start_of(GetCurrentProcess()) }?,
    })
}

/// The session in which a process runs.
pub(crate) fn session_of(pid: u32) -> Result<u32> {
    let mut session = 0;
    // SAFETY: Windows writes one number into `session`.
    unsafe { ProcessIdToSessionId(pid, &mut session) }?;
    Ok(session)
}

/// # Safety
///
/// `process` is an open handle of a process.
unsafe fn start_of(process: HANDLE) -> Result<u64> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the caller has the process open, and Windows writes one time into each place.
    unsafe { GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) }?;
    Ok(ticks(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_opened_only_if_it_is_the_same_one() {
        let own = own_process().unwrap();
        let rights = PROCESS_QUERY_LIMITED_INFORMATION;
        let process = Process::open_same(own, rights).unwrap();
        assert_eq!(process.start().unwrap(), own.start);
        let other = ProcId {
            start: own.start - 1,
            ..own
        };
        let gone = Process::open(u32::MAX, rights).unwrap_err();
        assert_eq!(Process::open_same(other, rights).unwrap_err(), gone);
        assert!(session_of(own.pid).is_ok());
    }
}
