//! Access tokens: whose rights a process or a thread has.

use super::error::{Context, Result, WinError};
use super::handle::{own, raw};
use super::sid::Sid;
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};
use std::sync::{Mutex, PoisonError};
use windows::Win32::Foundation::{
    ERROR_INVALID_SID, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, LUID_AND_ATTRIBUTES,
    LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SID_AND_ATTRIBUTES, SecurityAnonymous,
    SecurityIdentification, SecurityImpersonation, TOKEN_ACCESS_MASK, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_IMPERSONATE, TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_STATISTICS,
    TokenElevation, TokenElevationType, TokenElevationTypeFull, TokenElevationTypeLimited,
    TokenImpersonation, TokenIntegrityLevel, TokenIsAppContainer, TokenPrimary, TokenSessionId,
    TokenStatistics, TokenUser,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};
use windows::core::PCWSTR;

#[derive(Debug)]
pub struct Token(OwnedHandle);

/// Everything in a token that decides about rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenFacts {
    pub user: Sid,
    /// The Windows session: the one of the services is 0, and each signed-in user has another one.
    pub session: u32,
    pub integrity: Integrity,
    /// It can use administrator rights.
    pub elevated: bool,
    pub split: Split,
    /// An app from the Store or a part of a browser. It has fewer rights than its user.
    pub app_container: bool,
    /// The sign-in that it comes from. The two tokens of an administrator have different ones.
    pub logon: u64,
    pub level: Level,
}

/// How much Windows trusts a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Integrity(pub u32);

impl Integrity {
    pub const LOW: Self = Self(0x1000);
    /// Normal programs.
    pub const MEDIUM: Self = Self(0x2000);
    /// Programs with administrator rights.
    pub const HIGH: Self = Self(0x3000);
    pub const SYSTEM: Self = Self(0x4000);
}

/// Windows gives an administrator two tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// There is only one, for example because the user is no administrator.
    None,
    /// The one with administrator rights.
    Full,
    /// The one for normal programs.
    Limited,
}

/// What the holder of a token may do with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// The token of a process.
    Primary,
    Anonymous,
    /// Read who it is, and no more. This is what our service gets from a client.
    Identification,
    /// Act with it on this PC.
    Impersonation,
}

impl Token {
    /// With `rights` beside `TOKEN_QUERY`.
    pub fn of_process(process: &impl AsHandle, rights: TOKEN_ACCESS_MASK) -> Result<Self> {
        Self::open(raw(process), rights)
    }

    pub fn of_this_process() -> Result<Self> {
        // SAFETY: the call has no conditions. Its result stands for this process and is not closed.
        Self::open(unsafe { GetCurrentProcess() }, TOKEN_ACCESS_MASK(0))
    }

    fn open(process: HANDLE, rights: TOKEN_ACCESS_MASK) -> Result<Self> {
        let what = "open the token of a process";
        let mut token = HANDLE::default();
        // SAFETY: `process` is open during the call, and `token` outlives it.
        unsafe { OpenProcessToken(process, TOKEN_QUERY | rights, &raw mut token) }.context(what)?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(token, what) }.map(Self)
    }

    /// The token of the one whose rights this thread has now. With the error `ERROR_NO_TOKEN` it
    /// has those of the process.
    pub fn of_this_thread() -> Result<Self> {
        let what = "open the token of a thread";
        // The process opens it, not the one whose rights the thread has: a client allows our
        // service only to read who it is, so with its rights nothing can be opened.
        let open_as_self = true;
        let mut token = HANDLE::default();
        // SAFETY: the first argument stands for this thread and is not closed, and `token`
        // outlives the call.
        unsafe {
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_QUERY,
                open_as_self,
                &raw mut token,
            )
        }
        .context(what)?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(token, what) }.map(Self)
    }

    /// A copy for [`super::impersonation::with_token`]. This token must have been opened with
    /// `TOKEN_DUPLICATE`.
    pub fn to_act_with(&self) -> Result<Self> {
        let what = "copy a token";
        let mut token = HANDLE::default();
        // SAFETY: the token is open during the call, and `token` outlives it.
        unsafe {
            DuplicateTokenEx(
                raw(self),
                TOKEN_QUERY | TOKEN_IMPERSONATE,
                None,
                SecurityImpersonation,
                TokenImpersonation,
                &raw mut token,
            )
        }
        .context(what)?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(token, what) }.map(Self)
    }

    pub fn facts(&self) -> Result<TokenFacts> {
        let integrity = self.sid(TokenIntegrityLevel, "read the integrity of a token")?;
        let statistics = self.statistics()?;
        let LUID { LowPart, HighPart } = statistics.AuthenticationId;
        let split = self.number(TokenElevationType, "read the kind of a token")?;
        Ok(TokenFacts {
            user: self.sid(TokenUser, "read the user of a token")?,
            session: self.number(TokenSessionId, "read the session of a token")?,
            // Every level has a number. If not, the program is not trusted.
            integrity: Integrity(integrity.last_number().unwrap_or(0)),
            elevated: self.number(TokenElevation, "read the elevation of a token")? != 0,
            split: match split.cast_signed() {
                kind if kind == TokenElevationTypeFull.0 => Split::Full,
                kind if kind == TokenElevationTypeLimited.0 => Split::Limited,
                _ => Split::None,
            },
            app_container: self.number(TokenIsAppContainer, "read the container of a token")? != 0,
            logon: u64::from(HighPart.cast_unsigned()) << 32 | u64::from(LowPart),
            level: match statistics.ImpersonationLevel {
                _ if statistics.TokenType == TokenPrimary => Level::Primary,
                level if level == SecurityAnonymous => Level::Anonymous,
                level if level == SecurityIdentification => Level::Identification,
                _ => Level::Impersonation,
            },
        })
    }

    /// Fills `answer`.
    ///
    /// # Safety
    ///
    /// `T` must be what Windows writes for this class, and every content must be valid for it.
    unsafe fn ask<T>(
        &self,
        class: TOKEN_INFORMATION_CLASS,
        answer: &mut T,
        what: &'static str,
    ) -> Result<()> {
        let mut length = 0;
        // SAFETY: the token is open during the call, and Windows may write as many bytes as
        // `answer` has. The caller promises that they are valid there.
        unsafe {
            GetTokenInformation(
                raw(self),
                class,
                Some((&raw mut *answer).cast()),
                size_of::<T>() as u32,
                &raw mut length,
            )
        }
        .context(what)
    }

    /// For the classes whose answer is one number of 32 bits.
    fn number(&self, class: TOKEN_INFORMATION_CLASS, what: &'static str) -> Result<u32> {
        let mut answer = 0_u32;
        // SAFETY: every content is valid for a number.
        unsafe { self.ask(class, &mut answer, what) }?;
        Ok(answer)
    }

    fn statistics(&self) -> Result<TOKEN_STATISTICS> {
        let mut answer = TOKEN_STATISTICS::default();
        // SAFETY: the structure belongs to the class and consists of numbers.
        unsafe { self.ask(TokenStatistics, &mut answer, "read the kind of a token") }?;
        Ok(answer)
    }

    /// For `TOKEN_USER` and `TOKEN_MANDATORY_LABEL`, which both consist of one
    /// `SID_AND_ATTRIBUTES`.
    fn sid(&self, class: TOKEN_INFORMATION_CLASS, what: &'static str) -> Result<Sid> {
        /// Windows writes the identifier behind the structure and the pointer into it.
        #[repr(C)]
        #[derive(Default)]
        struct Answer {
            found: SID_AND_ATTRIBUTES,
            sid: [u64; 9],
        }
        let mut answer = Answer::default();
        // SAFETY: the structure belongs to the class. After it there is room for the longest
        // identifier, 68 bytes, and all of it consists of numbers and a pointer.
        unsafe { self.ask(class, &mut answer, what) }?;
        // SAFETY: the pointer leads into `answer`, which has not moved since the call.
        unsafe { Sid::copy(answer.found.Sid) }.ok_or(WinError::new(what, ERROR_INVALID_SID))
    }
}

impl AsHandle for Token {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

/// Windows counts a privilege for the whole process. If two threads used the same one, the first
/// to finish would take it away from the other.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Uses a privilege, such as `SE_DEBUG_NAME`, for one call. It must be one that the process has
/// but does not use yet. `act` must not call this function again.
pub fn with_privilege<T>(name: PCWSTR, act: impl FnOnce() -> Result<T>) -> Result<T> {
    let what = "use a privilege";
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: the call has no conditions. Its result stands for this process and is not closed.
    let token = Token::open(unsafe { GetCurrentProcess() }, TOKEN_ADJUST_PRIVILEGES)?;
    let mut privilege = LUID_AND_ATTRIBUTES {
        Luid: LUID::default(),
        Attributes: SE_PRIVILEGE_ENABLED,
    };
    // SAFETY: the name is a constant that ends with a 0, and the number outlives the call.
    unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &raw mut privilege.Luid) }
        .context(what)?;
    let on = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [privilege],
    };
    let mut restore = Restore {
        token,
        before: TOKEN_PRIVILEGES::default(),
    };
    let mut length = 0;
    // SAFETY: the token is open during the call. Both structures have room for one privilege, as
    // their length says, and outlive the call.
    let result = unsafe {
        AdjustTokenPrivileges(
            raw(&restore.token),
            false,
            Some(&raw const on),
            size_of::<TOKEN_PRIVILEGES>() as u32,
            Some(&raw mut restore.before),
            Some(&raw mut length),
        )
    };
    // SAFETY: the call has no conditions.
    let last = unsafe { GetLastError() };
    result.context(what)?;
    // The function also succeeds if the process does not have the privilege.
    if last == ERROR_NOT_ALL_ASSIGNED {
        return Err(WinError::new(what, last));
    }
    act()
}

/// Puts a privilege back, also after a panic.
struct Restore {
    token: Token,
    /// Empty if nothing was changed.
    before: TOKEN_PRIVILEGES,
}

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: the token is open, and Windows itself has filled the structure.
        let _ = unsafe {
            AdjustTokenPrivileges(
                raw(&self.token),
                false,
                Some(&raw const self.before),
                0,
                None,
                None,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_NO_SUCH_PRIVILEGE, ERROR_NO_TOKEN};
    use windows::Win32::Security::{
        ImpersonateAnonymousToken, ImpersonateSelf, PRIVILEGE_SET, PrivilegeCheck, RevertToSelf,
        SE_BACKUP_NAME, SE_CHANGE_NOTIFY_NAME, SE_TIME_ZONE_NAME, SE_UNDOCK_NAME,
        SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL,
    };
    use windows::core::{BOOL, w};

    #[test]
    fn the_facts_about_this_process_fit_together() {
        let facts = Token::of_this_process().unwrap().facts().unwrap();
        assert!(facts.user.to_string().starts_with("S-1-5-"));
        assert_ne!(facts.user, Sid::ANONYMOUS);
        assert!(facts.integrity >= Integrity::MEDIUM);
        assert_eq!(facts.elevated, facts.integrity >= Integrity::HIGH);
        assert_eq!(facts.level, Level::Primary);
        assert!(!facts.app_container);
        assert_ne!(facts.logon, 0);
        if facts.split != Split::None {
            assert_eq!(facts.elevated, facts.split == Split::Full);
        }
    }

    #[test]
    fn a_client_that_only_lets_us_look_can_still_be_read() {
        let process = Token::of_this_process().unwrap().facts().unwrap();
        let none = Token::of_this_thread().unwrap_err();
        assert!(none.is(ERROR_NO_TOKEN));

        // SAFETY: the calls have no conditions. This thread gets its own rights back below.
        unsafe { ImpersonateSelf(SecurityIdentification) }.unwrap();
        let facts = Token::of_this_thread().and_then(|token| token.facts());
        // SAFETY: as above.
        unsafe { RevertToSelf() }.unwrap();
        let expected = TokenFacts {
            level: Level::Identification,
            ..process
        };
        assert_eq!(facts.unwrap(), expected);
    }

    #[test]
    fn somebody_without_a_name_is_recognised() {
        // SAFETY: the argument stands for this thread, which gets its own rights back below.
        unsafe { ImpersonateAnonymousToken(GetCurrentThread()) }.unwrap();
        let facts = Token::of_this_thread().and_then(|token| token.facts());
        // SAFETY: the call has no conditions.
        unsafe { RevertToSelf() }.unwrap();
        // Windows does not open the token of somebody anonymous, or it names him so.
        if let Ok(facts) = facts {
            assert_eq!(facts.user, Sid::ANONYMOUS);
        }
    }

    #[test]
    fn a_program_with_less_trust_is_recognised() {
        // SAFETY: the call has no conditions. Its result stands for this process.
        let process = unsafe { GetCurrentProcess() };
        let token = Token::open(process, TOKEN_DUPLICATE).unwrap();
        let mut copy = HANDLE::default();
        // SAFETY: the token is open during the call, and `copy` outlives it.
        unsafe {
            DuplicateTokenEx(
                raw(&token),
                TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
                None,
                SecurityImpersonation,
                TokenImpersonation,
                &raw mut copy,
            )
        }
        .unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let copy = Token(unsafe { own(copy, "copy a token") }.unwrap());
        let low = crate::win::sid::integrity(Integrity::LOW.0);
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: low.psid(),
                Attributes: 0x20,
            },
        };
        // SAFETY: the token is open, and the structure and what it points to outlive the call.
        unsafe {
            SetTokenInformation(
                raw(&copy),
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of_val(&label) as u32,
            )
        }
        .unwrap();
        let facts = copy.facts().unwrap();
        assert_eq!(facts.integrity, Integrity::LOW);
        assert!(facts.integrity < Integrity::MEDIUM);
        assert_eq!(facts.level, Level::Impersonation);
    }

    /// Whether this process uses a privilege at the moment.
    fn used(name: PCWSTR) -> bool {
        let mut set = PRIVILEGE_SET {
            PrivilegeCount: 1,
            Control: 1,
            ..Default::default()
        };
        let mut answer = BOOL(0);
        let [privilege] = &mut set.Privilege;
        // SAFETY: the name ends with a 0, and the number outlives the call.
        unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &raw mut privilege.Luid) }.unwrap();
        let mut copy = HANDLE::default();
        // SAFETY: the token is open during the call, and `copy` outlives it.
        unsafe {
            DuplicateTokenEx(
                raw(&Token::open(GetCurrentProcess(), TOKEN_DUPLICATE).unwrap()),
                TOKEN_QUERY,
                None,
                SecurityIdentification,
                TokenImpersonation,
                &raw mut copy,
            )
        }
        .unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let copy = unsafe { own(copy, "copy a token") }.unwrap();
        // SAFETY: the token is open, and both structures outlive the call.
        unsafe { PrivilegeCheck(raw(&copy), &raw mut set, &raw mut answer) }.unwrap();
        answer.as_bool()
    }

    #[test]
    fn a_privilege_is_used_for_one_call_only() {
        // Every user has these two, and Windows turns them on only when they are needed.
        let name = [SE_UNDOCK_NAME, SE_TIME_ZONE_NAME]
            .into_iter()
            .find(|name| !used(*name))
            .unwrap();
        let inside = with_privilege(name, || Ok(used(name)));
        assert_eq!(inside, Ok(true));
        assert!(!used(name));
        let panic = std::panic::catch_unwind(|| with_privilege::<()>(name, || panic!("stop")));
        assert!(panic.is_err());
        assert!(!used(name));

        // One that is always on stays on.
        assert_eq!(with_privilege(SE_CHANGE_NOTIFY_NAME, || Ok(())), Ok(()));
        assert!(used(SE_CHANGE_NOTIFY_NAME));
    }

    #[test]
    fn a_privilege_that_the_process_does_not_have_is_an_error() {
        let wrong = with_privilege::<()>(w!("SeNoSuchPrivilege"), || panic!("it ran"));
        assert!(wrong.unwrap_err().is(ERROR_NO_SUCH_PRIVILEGE));
        if !Token::of_this_process().unwrap().facts().unwrap().elevated {
            let missing = with_privilege::<()>(SE_BACKUP_NAME, || panic!("it ran"));
            assert!(missing.unwrap_err().is(ERROR_NOT_ALL_ASSIGNED));
        }
    }
}
