//! COM, the way in which parts of Windows offer their functions as objects.

use std::marker::PhantomData;
use windows::{
    Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    },
    core::Result,
};

/// The calling thread can use COM as long as this lives. No object may live longer, or go to
/// another thread.
///
/// Objects of other programs send messages to this thread, so it has to wait with
/// [`super::Alarm::with_messages`].
#[derive(Debug)]
pub(crate) struct Apartment {
    /// It belongs to the thread that made it.
    thread: PhantomData<*const ()>,
}

impl Apartment {
    pub(crate) fn enter() -> Result<Self> {
        let kind = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
        // SAFETY: each success is followed by one `CoUninitialize` on the same thread, see below.
        unsafe { CoInitializeEx(None, kind) }.ok()?;
        Ok(Self {
            thread: PhantomData,
        })
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: this thread called `CoInitializeEx` with success, and this is the only answer to
        // it.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use windows::Win32::System::Com::{
        APTTYPE_MAINSTA, APTTYPE_STA, APTTYPEQUALIFIER, COINIT_MULTITHREADED, CoGetApartmentType,
    };

    #[test]
    fn com_ends_with_the_apartment() {
        let kind = || {
            let (mut kind, mut more) = (Default::default(), APTTYPEQUALIFIER::default());
            // SAFETY: Windows writes two numbers.
            unsafe { CoGetApartmentType(&mut kind, &mut more) }.map(|()| kind)
        };
        // In a thread of its own, because others may have made another choice.
        thread::spawn(move || {
            let outer = Apartment::enter().unwrap();
            drop(Apartment::enter().unwrap());
            // The first one of the program has a name of its own.
            assert!([APTTYPE_STA, APTTYPE_MAINSTA].contains(&kind().unwrap()));
            drop(outer);
            // SAFETY: the answer to it is below.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.unwrap();
            assert!(
                Apartment::enter().is_err(),
                "the thread had made another choice"
            );
            // SAFETY: this is the answer to the call above.
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }
}
