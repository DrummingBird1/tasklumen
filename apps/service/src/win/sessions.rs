//! Who is signed in to Windows, and whether he can see his screen.

use super::failure;
use crate::os::{Failure, Name, Presence, SignedIn};
use tasklumen_ipc::msg::{Refusal, SessionOp};
use tasklumen_ipc::win::error::{Context, Result as WinResult, WinError};
use tasklumen_ipc::win::wide::from_units;
use windows::Win32::Foundation::{
    ERROR_CTX_WINSTATION_NOT_FOUND, ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA,
};
use windows::Win32::System::RemoteDesktop::{
    WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSActive, WTSDisconnectSession, WTSFreeMemory,
    WTSINFOEX_LEVEL1_W, WTSINFOEXW, WTSLogoffSession, WTSQuerySessionInformationW,
    WTSSessionInfoEx,
};
use windows::core::PWSTR;

/// Memory of the functions for sessions.
struct WtsMem(PWSTR);

impl Drop for WtsMem {
    fn drop(&mut self) {
        // SAFETY: the memory comes from a successful call of `info`, belongs to us alone and is
        // freed only here.
        unsafe { WTSFreeMemory(self.0.0.cast()) };
    }
}

fn info(session: u32) -> WinResult<WTSINFOEX_LEVEL1_W> {
    let what = "read the state of a session";
    let mut answer = PWSTR::null();
    let mut size = 0;
    // SAFETY: without a server it is this PC. Both results outlive the call.
    unsafe {
        WTSQuerySessionInformationW(
            None,
            session,
            WTSSessionInfoEx,
            &raw mut answer,
            &raw mut size,
        )
    }
    .context(what)?;
    let memory = WtsMem(answer);
    if memory.0.is_null() || (size as usize) < size_of::<WTSINFOEXW>() {
        return Err(WinError::new(what, ERROR_INVALID_DATA));
    }
    // SAFETY: the memory is not null and has the size of the structure, which Windows has filled.
    let answer = unsafe { memory.0.0.cast::<WTSINFOEXW>().read_unaligned() };
    if answer.Level != 1 {
        return Err(WinError::new(what, ERROR_INVALID_DATA));
    }
    // SAFETY: at level 1 this is the part of the union that is filled. It consists of numbers, for
    // which every content is valid.
    Ok(unsafe { answer.Data.WTSInfoExLevel1 })
}

pub(super) fn presence(session: u32) -> Presence {
    let Ok(info) = info(session) else {
        return Presence::default();
    };
    Presence {
        unlocked: match info.SessionFlags.cast_unsigned() {
            WTS_SESSIONSTATE_UNLOCK => Some(true),
            WTS_SESSIONSTATE_LOCK => Some(false),
            _ => None,
        },
        connected: Some(info.SessionState == WTSActive),
    }
}

/// An error about a session that does not exist.
fn session_failure(error: WinError) -> Failure {
    if error.is(ERROR_FILE_NOT_FOUND) || error.is(ERROR_CTX_WINSTATION_NOT_FOUND) {
        Failure::Refused(Refusal::Gone)
    } else {
        failure(error)
    }
}

pub(super) fn signed_in(session: u32) -> Result<SignedIn, Failure> {
    let info = info(session).map_err(session_failure)?;
    let [domain, user] = [&info.DomainName[..], &info.UserName[..]].map(from_units);
    if user.is_empty() {
        return Err(Failure::Refused(Refusal::Gone));
    }
    let [domain, user] = [&domain, &user].map(|text| text.to_string_lossy());
    Ok(SignedIn {
        name: Name::new(&format!("{domain}\\{user}")),
        since: info.LogonTime,
    })
}

/// Does not wait until it has happened. That can take long, because programs may ask their user
/// whether to save something.
pub(super) fn change(session: u32, op: SessionOp) -> Result<(), Failure> {
    let wait = false;
    // SAFETY: without a server it is this PC. There are no other conditions.
    let result = unsafe {
        match op {
            SessionOp::Disconnect => WTSDisconnectSession(None, session, wait),
            SessionOp::SignOff => WTSLogoffSession(None, session, wait),
        }
    };
    result.context("change a session").map_err(session_failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::process::Process;

    /// No PC has that many sessions.
    const NOBODY: u32 = 0x7fff_fff0;

    #[test]
    fn this_session_belongs_to_this_user() {
        let session = Process::current().unwrap().session().unwrap();
        // Tests can also run in the session of the services, which belongs to nobody.
        if session == 0 {
            assert_eq!(signed_in(0), Err(Failure::Refused(Refusal::Gone)));
            return;
        }
        assert!(presence(session).connected.is_some());
        let user = signed_in(session).unwrap();
        let expected = std::env::var("USERNAME").unwrap().to_lowercase();
        let found = user.name.s.as_str().to_lowercase();
        assert!(found.ends_with(&format!("\\{expected}")), "{found}");
        assert!(user.since > 0);
        assert_eq!(signed_in(session), Ok(user));
    }

    #[test]
    fn a_session_that_does_not_exist_is_gone() {
        assert_eq!(presence(NOBODY), Presence::default());
        let gone = Failure::Refused(Refusal::Gone);
        assert_eq!(signed_in(NOBODY), Err(gone));
        assert_eq!(change(NOBODY, SessionOp::Disconnect), Err(gone));
    }
}
