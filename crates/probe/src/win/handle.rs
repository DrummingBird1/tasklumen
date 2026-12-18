//! Handles, and waiting.

use std::os::windows::io::{FromRawHandle, IntoRawHandle, OwnedHandle};
use std::time::Duration;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateWaitableTimerExW, INFINITE, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
            SetWaitableTimerEx, TIMER_MODIFY_STATE, WaitForMultipleObjects, WaitForSingleObject,
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
            PeekMessageW, QS_ALLINPUT,
        },
    },
    core::{PCWSTR, Result},
};

/// A handle that is closed at the end.
#[derive(Debug)]
pub(crate) struct Handle(HANDLE);

// SAFETY: the number means the same in every thread of the process, and Windows locks the object
// behind it itself.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    /// # Safety
    ///
    /// `raw` is open, `CloseHandle` is the right way to close it, and nobody else does that.
    pub(crate) unsafe fn own(raw: HANDLE) -> Self {
        Self(raw)
    }

    /// Valid only as long as `self` lives.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }

    /// For code that keeps handles in the types of the standard library.
    pub(crate) fn into_owned(self) -> OwnedHandle {
        let raw = self.0;
        std::mem::forget(self);
        // SAFETY: the handle is open and was only ours. `forget` keeps `Drop` from closing it, so
        // the new owner is the only one.
        unsafe { OwnedHandle::from_raw_handle(raw.0) }
    }
}

impl From<OwnedHandle> for Handle {
    fn from(handle: OwnedHandle) -> Self {
        // SAFETY: an owned handle is open, `CloseHandle` closes it, and from now on only we have it.
        unsafe { Self::own(HANDLE(handle.into_raw_handle())) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: whoever made this value promised that the handle is open and only ours.
        let closed = unsafe { CloseHandle(self.0) };
        debug_assert!(closed.is_ok(), "{closed:?}");
    }
}

/// A bell for one thread. If nobody listens when it rings, the next one who does hears it.
#[derive(Debug)]
pub(crate) struct Event(Handle);

impl Event {
    pub(crate) fn new() -> Result<Self> {
        // SAFETY: no pointer is passed, and the new handle belongs to nobody yet.
        let handle = unsafe { Handle::own(CreateEventW(None, false, false, PCWSTR::null())?) };
        Ok(Self(handle))
    }

    pub(crate) fn ring(&self) {
        // SAFETY: the handle is open.
        let rung = unsafe { SetEvent(self.0.raw()) };
        debug_assert!(rung.is_ok(), "{rung:?}");
    }

    /// Waits until it rings (`true`) or the time is over (`false`). `None` waits for ever.
    pub(crate) fn wait(&self, time: Option<Duration>) -> bool {
        let time = time.map_or(INFINITE, milliseconds);
        // SAFETY: the handle is open as long as this call lasts.
        let ended = unsafe { WaitForSingleObject(self.0.raw(), time) };
        ended == WAIT_OBJECT_0
    }

    /// For a thread that waits for other things too, and for a part of Windows that rings it.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }
}

/// Wakes a thread after some time, and not exactly: Windows can then wake several programs at once
/// and let the processor sleep longer.
#[derive(Debug)]
pub(crate) struct Alarm {
    timer: Option<Handle>,
    /// The thread answers messages while it waits.
    messages: bool,
}

impl Alarm {
    pub(crate) fn new() -> Self {
        let rights = TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        // SAFETY: no pointer is passed, and the new handle belongs to nobody yet.
        let timer = unsafe {
            CreateWaitableTimerExW(None, PCWSTR::null(), 0, rights.0)
                .map(|timer| Handle::own(timer))
        };
        Self {
            timer: timer.ok(),
            messages: false,
        }
    }

    /// For a thread that owns a window, or that uses COM with a window of its own. If it did not
    /// answer, a program that tells all windows something would have to wait for it.
    pub(crate) fn with_messages() -> Self {
        Self {
            messages: true,
            ..Self::new()
        }
    }

    /// Waits until the bell rings (`true`) or the time is over (`false`). It can be late by
    /// `delay`. Without a time, only the bell ends it.
    pub(crate) fn wait(&self, bell: &Event, time: Option<Duration>, delay: Duration) -> bool {
        match (time, &self.timer) {
            (None, _) if self.messages => wait_for_first(&[bell.raw()], true) == Some(0),
            (Some(time), Some(timer)) if set(timer, time, delay) => {
                wait_for_first(&[bell.raw(), timer.raw()], self.messages) == Some(0)
            }
            _ => bell.wait(time),
        }
    }
}

/// Waits without a limit, and says which of the handles was the first. With `messages`, the thread
/// answers messages in the meantime. All handles have to be open.
pub(super) fn wait_for_first(handles: &[HANDLE], messages: bool) -> Option<usize> {
    loop {
        // SAFETY: the handles are open as long as this call lasts.
        let first = unsafe {
            if messages {
                let (wake, flags) = (QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                MsgWaitForMultipleObjectsEx(Some(handles), INFINITE, wake, flags)
            } else {
                WaitForMultipleObjects(handles, false, INFINITE)
            }
        };
        let place = first.0.checked_sub(WAIT_OBJECT_0.0)? as usize;
        if messages && place == handles.len() {
            answer_messages();
        } else {
            return (place < handles.len()).then_some(place);
        }
    }
}

fn answer_messages() {
    let mut message = MSG::default();
    // SAFETY: Windows writes one message, which then goes to the window that it is for.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

fn set(timer: &Handle, time: Duration, delay: Duration) -> bool {
    // In units of 100 ns. Windows counts from now if the number is negative.
    let units = i64::try_from(time.as_nanos().div_euclid(100)).unwrap_or(i64::MAX);
    let due = units.saturating_neg();
    // SAFETY: Windows reads `due` during the call. There is no function to call back.
    unsafe { SetWaitableTimerEx(timer.raw(), &due, 0, None, None, None, milliseconds(delay)) }
        .is_ok()
}

/// `u32::MAX` would mean "for ever".
fn milliseconds(time: Duration) -> u32 {
    u32::try_from(time.as_millis()).map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, thread, time::Instant};

    const SHORT: Duration = Duration::from_millis(30);

    #[test]
    fn a_bell_is_heard_once_also_when_it_rang_before() {
        let bell = Event::new().unwrap();
        bell.ring();
        bell.ring();
        assert!(bell.wait(None));
        assert!(!bell.wait(Some(Duration::ZERO)));
    }

    #[test]
    fn an_alarm_ends_with_the_time_or_with_the_bell() {
        let bell = Arc::new(Event::new().unwrap());
        for alarm in [Alarm::new(), Alarm::with_messages()] {
            assert!(alarm.timer.is_some());
            let begin = Instant::now();
            assert!(!alarm.wait(&bell, Some(SHORT), Duration::ZERO));
            // Windows counts in steps of up to 16 ms.
            assert!(begin.elapsed() >= SHORT - Duration::from_millis(16));

            let other = bell.clone();
            let ringer = thread::spawn(move || {
                thread::sleep(SHORT);
                other.ring();
            });
            assert!(alarm.wait(&bell, Some(Duration::from_secs(60)), Duration::ZERO));
            ringer.join().unwrap();
            // The time of the last call is still set, but it must not end this one.
            bell.ring();
            assert!(alarm.wait(&bell, None, Duration::ZERO));
        }
    }

    #[test]
    fn without_a_timer_the_bell_still_keeps_the_time() {
        let bell = Event::new().unwrap();
        let alarm = Alarm {
            timer: None,
            messages: false,
        };
        assert!(!alarm.wait(&bell, Some(SHORT), Duration::ZERO));
        assert_eq!(milliseconds(Duration::MAX), INFINITE - 1);
    }
}
