//! The rights of the administrator who has approved.

use crate::os::Failure;
use tasklumen_ipc::win::error::{Context, Result as WinResult, WinError};
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::impersonation::with_token;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::token::{Integrity, Token};
use windows::Win32::Foundation::{
    DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, ERROR_ACCESS_DENIED, HANDLE,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_DEBUG_NAME,
    SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_DUPLICATE, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

/// A copy of his token. Everything that is done for a client goes through [`Rights::act`], so
/// Windows checks what this administrator may do, and not what the service may do.
#[derive(Debug)]
pub(crate) struct Rights(Token);

impl Rights {
    /// Of a program that has administrator rights. `sign_in` is what the pipe has said about its
    /// user.
    pub(super) fn of(process: &Process, sign_in: u64) -> WinResult<Self> {
        let token = process.token(TOKEN_DUPLICATE)?;
        let facts = token.facts()?;
        if facts.logon != sign_in || !facts.elevated || facts.integrity < Integrity::HIGH {
            let what = "use the rights of an administrator";
            return Err(WinError::new(what, ERROR_ACCESS_DENIED));
        }
        Self::copy(&token)
    }

    fn copy(token: &Token) -> WinResult<Self> {
        let token = token.to_act_with()?;
        enable_debug(&token)?;
        Ok(Self(token))
    }

    /// Does something with these rights, on this thread. Without them it is not done at all.
    pub(super) fn act<T>(&self, act: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
        with_token(&self.0, act).unwrap_or(Err(Failure::NoRights))
    }

    /// Those of the user who runs the tests. They need no administrator.
    #[cfg(test)]
    pub(super) fn of_this_user() -> Self {
        let token = Process::current().unwrap().token(TOKEN_DUPLICATE).unwrap();
        Self::copy(&token).unwrap()
    }
}

/// Without this privilege an administrator cannot open the programs of other users. Windows gives
/// it to him switched off. It is switched on in our copy of the token and nowhere else.
///
/// A policy can have taken it away from him. Then he can do less, and that is no error.
fn enable_debug(token: &Token) -> WinResult<()> {
    let what = "switch a privilege on";
    let mut handle = HANDLE::default();
    let rights = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
    // SAFETY: both processes are this one, and the value that stands for it is not closed. The
    // token is open during the call, and `handle` outlives it.
    unsafe {
        let this = GetCurrentProcess();
        let options = DUPLICATE_HANDLE_OPTIONS(0);
        let source = raw(token);
        DuplicateHandle(
            this,
            source,
            this,
            &raw mut handle,
            rights.0,
            false,
            options,
        )
    }
    .context(what)?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    let token = unsafe { own(handle, what) }?;

    let mut privilege = LUID_AND_ATTRIBUTES {
        Attributes: SE_PRIVILEGE_ENABLED,
        ..Default::default()
    };
    // SAFETY: the name is a constant that ends with a 0, and the number outlives the call.
    unsafe { LookupPrivilegeValueW(PCWSTR::null(), SE_DEBUG_NAME, &raw mut privilege.Luid) }
        .context(what)?;
    let on = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [privilege],
    };
    // SAFETY: the token is open, and the structure holds one privilege, as it says. Nothing is
    // asked back. If the token does not have the privilege, the call succeeds all the same.
    unsafe { AdjustTokenPrivileges(raw(&token), false, Some(&raw const on), 0, None, None) }
        .context(what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::token::Level;
    use windows::Win32::Security::{PRIVILEGE_SET, PrivilegeCheck, TOKEN_ACCESS_MASK};
    use windows::core::BOOL;

    /// Whether the token has the privilege and uses it.
    fn has_debug(token: &Token) -> bool {
        let mut needed = PRIVILEGE_SET {
            PrivilegeCount: 1,
            ..Default::default()
        };
        let mut answer = BOOL(0);
        // SAFETY: the name is a constant that ends with a 0, the token is open, and everything
        // else outlives the two calls.
        unsafe {
            let luid = &raw mut needed.Privilege[0].Luid;
            LookupPrivilegeValueW(PCWSTR::null(), SE_DEBUG_NAME, luid).unwrap();
            PrivilegeCheck(raw(token), &raw mut needed, &raw mut answer).unwrap();
        }
        answer.as_bool()
    }

    #[test]
    fn a_program_without_administrator_rights_has_none_to_give() {
        let this = Process::current().unwrap();
        let facts = this.token(TOKEN_ACCESS_MASK(0)).unwrap().facts().unwrap();
        let rights = Rights::of(&this, facts.logon);
        assert_eq!(rights.is_ok(), facts.elevated);
        // Another sign-in than the one that the pipe has named.
        let error = Rights::of(&this, facts.logon + 1).unwrap_err();
        assert!(error.is(ERROR_ACCESS_DENIED));
    }

    #[test]
    fn the_copy_acts_as_the_administrator_and_can_open_everything() {
        let rights = Rights::of_this_user();
        let inside = rights.act(|| {
            let token = Token::of_this_thread().unwrap();
            let facts = token.facts().unwrap();
            assert_eq!(facts.level, Level::Impersonation);
            // Only an administrator has the privilege at all.
            assert_eq!(has_debug(&token), facts.elevated);
            Ok(facts.user)
        });
        let this = Token::of_this_process().unwrap().facts().unwrap();
        assert_eq!(inside, Ok(this.user));
        // The thread has its own rights again.
        assert!(Token::of_this_thread().is_err());
    }
}
