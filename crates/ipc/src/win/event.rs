//! Events: how one program tells another that something has happened.

use super::error::{Context, Result};
use super::handle::{own, raw};
use super::sd::{EVENT_SDDL, LocalSd};
use super::wait::wait_any;
use super::wide::Wide;
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError};
use windows::Win32::System::Threading::{
    CREATE_EVENT_MANUAL_RESET, CreateEventExW, CreateEventW, EVENT_MODIFY_STATE, OpenEventW,
    ResetEvent, SYNCHRONIZATION_ACCESS_RIGHTS, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
};
use windows::core::PCWSTR;

/// All that a user of one of our events may do with it.
const RIGHTS: SYNCHRONIZATION_ACCESS_RIGHTS =
    SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZATION_SYNCHRONIZE.0 | EVENT_MODIFY_STATE.0);

/// It stays set until somebody resets it.
#[derive(Debug)]
pub struct Event(OwnedHandle);

/// What [`Event::create`] found.
#[derive(Debug)]
pub struct Created {
    pub event: Event,
    /// Somebody else has created it before us, perhaps with another access list.
    pub existed: bool,
}

impl Event {
    /// For use inside this program.
    pub fn unnamed() -> Result<Self> {
        let what = "create an event";
        // SAFETY: without a name and a security descriptor there is nothing to get wrong.
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.context(what)?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(event, what) }.map(Self)
    }

    /// One of those in [`crate::names::object`]. Programs with other rights and of other accounts
    /// in this Windows session can wait for it and set it.
    pub fn create(name: &str) -> Result<Created> {
        Self::create_with(name, EVENT_SDDL)
    }

    fn create_with(name: &str, sddl: &str) -> Result<Created> {
        let what = "create an event with a name";
        let name = Wide::new(name)?;
        let security = LocalSd::new(sddl)?;
        // SAFETY: the name ends with a 0, and the security descriptor outlives the call.
        let event = unsafe {
            CreateEventExW(
                Some(std::ptr::from_ref(security.attributes())),
                name.pcwstr(),
                CREATE_EVENT_MANUAL_RESET,
                // Not more than we need: the one that exists may not give more.
                RIGHTS.0,
            )
        };
        // SAFETY: the call has no conditions.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let event = unsafe { own(event.context(what)?, what) }.map(Self)?;
        Ok(Created { event, existed })
    }

    /// `None`: nobody has created it.
    pub fn open(name: &str) -> Result<Option<Self>> {
        let what = "open an event";
        let name = Wide::new(name)?;
        // SAFETY: the name ends with a 0.
        let event = unsafe { OpenEventW(RIGHTS, false, name.pcwstr()) }.context(what);
        match event {
            // SAFETY: the call succeeded, so this is a new handle that only we have.
            Ok(event) => unsafe { own(event, what) }.map(|event| Some(Self(event))),
            Err(error) if error.is(ERROR_FILE_NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn set(&self) -> Result<()> {
        // SAFETY: the event is open during the call.
        unsafe { SetEvent(raw(self)) }.context("set an event")
    }

    pub fn reset(&self) -> Result<()> {
        // SAFETY: the event is open during the call.
        unsafe { ResetEvent(raw(self)) }.context("reset an event")
    }

    /// Whether it was set before the time was over.
    pub fn wait(&self, timeout: Duration) -> Result<bool> {
        Ok(wait_any(&[self.as_handle()], Some(timeout))?.is_some())
    }
}

impl AsHandle for Event {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Nonce;
    use crate::names::object;
    use crate::win::random;

    #[test]
    fn two_programs_meet_at_a_name() {
        let name = object::self_test(random::nonce().unwrap());
        assert!(Event::open(&name).unwrap().is_none());
        let first = Event::create(&name).unwrap();
        assert!(!first.existed);
        assert!(!first.event.wait(Duration::ZERO).unwrap());

        let second = Event::create(&name).unwrap();
        assert!(second.existed);
        second.event.set().unwrap();
        assert!(first.event.wait(Duration::ZERO).unwrap());
        first.event.reset().unwrap();
        assert!(!second.event.wait(Duration::ZERO).unwrap());

        // It goes when the last one has closed it.
        drop((first, second));
        assert!(Event::open(&name).unwrap().is_none());
    }

    #[test]
    fn a_name_cannot_be_cut_short() {
        assert!(Event::create(&object::ready(Nonce([0; 16])).replace('0', "\0")).is_err());
    }
}
