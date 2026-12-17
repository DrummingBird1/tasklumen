//! Who is signed in.

use super::{OrWhy, WtsList, WtsMemory, text};
use std::{ptr::null_mut, time::Duration};
use tasklumen_core::model::{SessionState, Why};
use windows::{
    Win32::{
        System::{
            RemoteDesktop::{
                WTS_CONNECTSTATE_CLASS, WTS_CURRENT_SERVER_HANDLE, WTS_INFO_CLASS,
                WTS_SESSION_INFO_1W, WTSActive, WTSClientName, WTSConnected, WTSDisconnected,
                WTSEnumerateSessionsExW, WTSINFOW, WTSQuerySessionInformationW, WTSSessionInfo,
                WTSTypeSessionInfoLevel1,
            },
            SystemInformation::GetTickCount,
        },
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    },
    core::PWSTR,
};

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub(crate) id: u32,
    pub(crate) state: SessionState,
    /// Empty if nobody is signed in there.
    pub(crate) user: String,
}

/// What Windows knows about the time of a session.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Times {
    /// On the clock of [`tasklumen_core::model::ProcId::start`]. `None` for a session without a
    /// user.
    pub(crate) signin: Option<u64>,
    /// Since the last input. Windows does not always say it.
    pub(crate) idle: Option<Duration>,
}

pub(crate) fn sessions() -> Result<Vec<Session>, Why> {
    let [mut level, mut count] = [1, 0];
    let mut first = null_mut::<WTS_SESSION_INFO_1W>();
    // SAFETY: Windows writes an address and a number. The list belongs to nobody yet.
    let list = unsafe {
        WTSEnumerateSessionsExW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            &mut level,
            0,
            &mut first,
            &mut count,
        )
        .or_why()?;
        WtsList::own(WTSTypeSessionInfoLevel1, first, count).ok_or(Why::SourceFailed)?
    };
    let session = |row: &WTS_SESSION_INFO_1W| Session {
        id: row.SessionId,
        state: state_of(row.State),
        // SAFETY: the text belongs to the list, which is still there.
        user: unsafe { words(row.pUserName) },
    };
    Ok(list.rows().iter().map(session).collect())
}

pub(crate) fn times(session: u32) -> Result<Times, Why> {
    // SAFETY: this is the structure for this question.
    let info = unsafe { ask::<WTSINFOW>(session, WTSSessionInfo) }?;
    // SAFETY: `ask` has checked that the whole structure is there. It does not have to lie at a
    // round address.
    let info = unsafe { info.raw().read_unaligned() };
    let time = |time: i64| u64::try_from(time).ok().filter(|time| *time > 0);
    // Both in units of 100 ns.
    let idle = time(info.CurrentTime).zip(time(info.LastInputTime));
    Ok(Times {
        signin: time(info.LogonTime),
        idle: idle
            .map(|(now, last)| Duration::from_micros(now.saturating_sub(last).div_euclid(10))),
    })
}

/// The PC from which a remote session comes. Empty for somebody who sits in front of this one.
pub(crate) fn client(session: u32) -> Result<String, Why> {
    // SAFETY: the answer to this question is text.
    let name = unsafe { ask::<u16>(session, WTSClientName) }?;
    // SAFETY: the text ends with a zero, and it is still there.
    Ok(unsafe { words(PWSTR(name.raw().cast_mut())) })
}

/// How long the user of this program has not touched anything.
pub(crate) fn own_idle() -> Result<Duration, Why> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` says how long it is.
    unsafe { GetLastInputInfo(&mut last) }.or_why()?;
    // SAFETY: the function has no conditions.
    let now = unsafe { GetTickCount() };
    // Both begin again at zero after 49 days.
    Ok(Duration::from_millis(now.wrapping_sub(last.dwTime).into()))
}

/// # Safety
///
/// `T` is what Windows answers to this question, or what the answer begins with.
unsafe fn ask<T>(session: u32, question: WTS_INFO_CLASS) -> Result<WtsMemory<T>, Why> {
    let mut answer = PWSTR::null();
    let mut length = 0;
    // SAFETY: Windows writes an address and a number. The memory belongs to nobody yet.
    let memory = unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            session,
            question,
            &mut answer,
            &mut length,
        )
        .or_why()?;
        WtsMemory::own(answer.0.cast::<T>()).ok_or(Why::SourceFailed)?
    };
    if (length as usize) < size_of::<T>() {
        return Err(Why::SourceFailed);
    }
    Ok(memory)
}

/// # Safety
///
/// `words` is null, or points to text with a zero at the end.
unsafe fn words(words: PWSTR) -> String {
    if words.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises it.
    text(unsafe { words.as_wide() })
}

fn state_of(state: WTS_CONNECTSTATE_CLASS) -> SessionState {
    match state {
        state if state == WTSActive => SessionState::Active,
        state if state == WTSConnected => SessionState::Connected,
        state if state == WTSDisconnected => SessionState::Disconnected,
        _ => SessionState::Other,
    }
}
