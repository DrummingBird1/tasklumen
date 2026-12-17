//! Acting with the rights of somebody else, on one thread and for a short time.

use super::error::{Context, Result, WinError};
use super::handle::raw;
use super::token::{Level, Token};
use std::cell::Cell;
use std::marker::PhantomData;
use std::os::windows::io::AsHandle;
use windows::Win32::Foundation::{ERROR_ALREADY_INITIALIZED, ERROR_BAD_IMPERSONATION_LEVEL};
use windows::Win32::Security::{ImpersonateLoggedOnUser, RevertToSelf};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// While this exists, the thread has the rights of somebody else. Afterwards it has those of the
/// process again. If Windows cannot do that, the program ends at once: nothing may go on with
/// rights that it is not meant to have.
#[derive(Debug)]
#[must_use]
pub struct Impersonation {
    revert: fn() -> windows::core::Result<()>,
    /// It belongs to its thread.
    _not_send: PhantomData<*const ()>,
}

impl Impersonation {
    /// The rights of the one who wrote the last message that was read from this pipe. Nothing has
    /// been read yet: `ERROR_CANNOT_IMPERSONATE`.
    ///
    /// After an error the connection must be closed. Going on would mean that the thread still has
    /// the rights of the service.
    pub fn of_pipe_client(pipe: &impl AsHandle) -> Result<Self> {
        Self::start(|| {
            // SAFETY: the pipe is open during the call.
            unsafe { ImpersonateNamedPipeClient(raw(pipe)) }.context("act as the client of a pipe")
        })
    }

    /// Only for a token of [`Token::to_act_with`].
    pub fn of_token(token: &Token) -> Result<Self> {
        let what = "act with the rights of a token";
        let rights = Self::start(|| {
            // SAFETY: the token is open during the call.
            unsafe { ImpersonateLoggedOnUser(raw(token)) }.context(what)
        })?;
        // Windows does not say so if it only allows to look at the token. Then every call that
        // follows would fail for a reason that nobody understands.
        if Token::of_this_thread()?.facts()?.level != Level::Impersonation {
            return Err(WinError::new(what, ERROR_BAD_IMPERSONATION_LEVEL));
        }
        Ok(rights)
    }

    fn start(begin: impl FnOnce() -> Result<()>) -> Result<Self> {
        // The end of an inner one would give the rights of the process to the rest of the outer
        // one.
        if ACTIVE.replace(true) {
            let what = "act with the rights of two at once";
            return Err(WinError::new(what, ERROR_ALREADY_INITIALIZED));
        }
        if let Err(error) = begin() {
            ACTIVE.set(false);
            return Err(error);
        }
        Ok(Self {
            // SAFETY: the call has no conditions.
            revert: || unsafe { RevertToSelf() },
            _not_send: PhantomData,
        })
    }
}

impl Drop for Impersonation {
    fn drop(&mut self) {
        if (self.revert)().is_err() {
            std::process::abort();
        }
        ACTIVE.set(false);
    }
}

/// Runs `act` with the rights of a token of [`Token::to_act_with`]. If it cannot have them, it does
/// not run.
pub fn with_token<T>(token: &Token, act: impl FnOnce() -> T) -> Result<T> {
    let _rights = Impersonation::of_token(token)?;
    Ok(act())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::process::Process;
    use crate::win::testing;
    use windows::Win32::Foundation::{E_FAIL, ERROR_NO_TOKEN};
    use windows::Win32::Security::{TOKEN_ACCESS_MASK, TOKEN_DUPLICATE};

    fn own_token() -> Token {
        let process = Process::current().unwrap();
        let token = Token::of_process(&process, TOKEN_DUPLICATE).unwrap();
        token.to_act_with().unwrap()
    }

    fn has_own_rights() -> bool {
        Token::of_this_thread().is_err_and(|error| error.is(ERROR_NO_TOKEN))
    }

    #[test]
    fn the_rights_end_with_the_call() {
        let token = own_token();
        let inside = with_token(&token, || Token::of_this_thread().unwrap().facts().unwrap());
        assert_eq!(inside, token.facts());
        assert!(has_own_rights());

        let panic = std::panic::catch_unwind(|| with_token(&token, || panic!("stop")));
        assert!(panic.is_err());
        assert!(has_own_rights());
        assert!(with_token(&token, || ()).is_ok());
    }

    #[test]
    fn two_at_once_are_refused_and_the_first_one_stays() {
        let token = own_token();
        let error = with_token(&token, || {
            let error = with_token(&token, || panic!("it ran")).unwrap_err();
            assert!(!has_own_rights());
            error
        });
        assert!(error.unwrap().is(ERROR_ALREADY_INITIALIZED));
        assert!(has_own_rights());
    }

    #[test]
    fn a_token_that_is_not_for_acting_is_refused() {
        let process = Process::current().unwrap();
        let only_look = Token::of_process(&process, TOKEN_ACCESS_MASK(0)).unwrap();
        assert!(with_token(&only_look, || panic!("it ran")).is_err());
        assert!(has_own_rights());
        // The next one works again.
        assert!(with_token(&own_token(), || ()).is_ok());
    }

    #[test]
    fn rights_that_cannot_be_given_back_end_the_program() {
        let this = "win::impersonation::tests::rights_that_cannot_be_given_back_end_the_program";
        let Some(end) = testing::child(this) else {
            drop(Impersonation {
                revert: || Err(E_FAIL.into()),
                _not_send: PhantomData,
            });
            return;
        };
        // The code that Windows gives to a program that ended itself in an emergency.
        assert_eq!(end.code(), Some(0xc000_0409_u32.cast_signed()));
    }
}
