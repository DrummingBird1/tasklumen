//! Waiting for events, processes and whatever else Windows can signal.

use super::error::{Result, WinError};
use super::handle::raw;
use std::os::windows::io::BorrowedHandle;
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};

/// Waits until one of the objects is signalled and returns the first such index, or `None` after
/// `timeout`. At least one object, and at most 64.
pub fn wait_any(
    objects: &[BorrowedHandle<'_>],
    timeout: Option<Duration>,
) -> Result<Option<usize>> {
    let what = "wait";
    // Windows would wait for ever for nothing, and for more than 64 not at all.
    if objects.is_empty() || objects.len() > 64 {
        return Err(WinError::new(what, ERROR_INVALID_PARAMETER));
    }
    let handles: Vec<_> = objects.iter().map(raw).collect();
    // SAFETY: the handles are borrowed, so they stay open during the call.
    let result = unsafe { WaitForMultipleObjects(&handles, false, milliseconds(timeout)) };
    if result == WAIT_TIMEOUT {
        return Ok(None);
    }
    let index = result.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    if index < objects.len() {
        Ok(Some(index))
    } else {
        Err(WinError::last(what))
    }
}

/// Rounded up, so that a short time never becomes none. A very long one does not become "for
/// ever".
fn milliseconds(timeout: Option<Duration>) -> u32 {
    let Some(timeout) = timeout else {
        return INFINITE;
    };
    let rounded = timeout.saturating_add(Duration::from_nanos(999_999));
    u32::try_from(rounded.as_millis())
        .unwrap_or(INFINITE)
        .min(INFINITE.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::event::Event;
    use std::os::windows::io::AsHandle;

    #[test]
    fn the_first_signal_ends_the_waiting() {
        let events = [(); 3].map(|()| Event::unnamed().unwrap());
        let all: Vec<_> = events.iter().map(AsHandle::as_handle).collect();
        let short = Some(Duration::from_millis(1));
        assert_eq!(wait_any(&all, short), Ok(None));
        events[2].set().unwrap();
        assert_eq!(wait_any(&all, None), Ok(Some(2)));
        events[1].set().unwrap();
        assert_eq!(wait_any(&all, short), Ok(Some(1)));
        assert!(wait_any(&[], short).is_err());
        assert!(wait_any(&vec![all[0]; 65], short).is_err());
    }

    #[test]
    fn a_time_keeps_its_meaning() {
        assert_eq!(milliseconds(None), u32::MAX);
        assert_eq!(milliseconds(Some(Duration::ZERO)), 0);
        assert_eq!(milliseconds(Some(Duration::from_nanos(1))), 1);
        assert_eq!(milliseconds(Some(Duration::from_secs(2))), 2000);
        assert_eq!(milliseconds(Some(Duration::MAX)), u32::MAX - 1);
    }
}
