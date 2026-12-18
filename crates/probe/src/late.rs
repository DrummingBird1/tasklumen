//! Functions that some versions of Windows do not have, or that Microsoft does not document.
//!
//! They are looked up while the program runs, so that it also starts where they are missing.

/// The performance counters of Windows.
pub(crate) mod counters;
/// Windows that hang.
pub(crate) mod desktop;
/// The event log of Windows.
#[cfg(feature = "engine")]
pub(crate) mod events;
/// For questions, and for the check before something is done to a process.
/// Who uses a file.
pub(crate) mod lockers;
pub(crate) mod query;
/// For the list of processes, the processor and the memory.
pub(crate) mod sampling;
/// The Security Center of Windows.
pub(crate) mod security;
#[cfg(feature = "service")]
pub(crate) mod suspend;

use crate::win::{OrWhy, why, wide};
use std::{ffi::CStr, fmt, mem, sync::OnceLock};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{ERROR_PROC_NOT_FOUND, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{PCSTR, PCWSTR},
};

/// A library of Windows. It stays loaded until the program ends, so its functions can be kept.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Library(HMODULE);

// SAFETY: it is the address of the library. It means the same in every thread, and nobody unloads
// the library.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

impl Library {
    /// Looks only in the system folder. A file with this name next to the program is not used.
    pub(crate) fn open(name: &str) -> Result<Self, Why> {
        let name = wide(name);
        // SAFETY: the name ends with a zero and lives as long as the call.
        let library =
            unsafe { LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
        library.or_why().map(Self)
    }

    /// `NotSupported` if this version of Windows does not have it.
    ///
    /// # Safety
    ///
    /// `F` is the type of this function: `unsafe extern "system" fn`, with the same parameters and
    /// the same result.
    pub(crate) unsafe fn function<F: Copy>(self, name: &CStr) -> Result<F, Why> {
        const { assert!(size_of::<F>() == size_of::<usize>(), "no function") };
        // SAFETY: the library is loaded, and the name ends with a zero.
        let address = unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) };
        let address = address.ok_or_else(missing)?;
        // SAFETY: both are addresses of functions and have the same size. The caller knows the type.
        Ok(unsafe { mem::transmute_copy(&address) })
    }
}

/// Its number is kept for `tl doctor` too.
fn missing() -> Why {
    why(&ERROR_PROC_NOT_FOUND.into())
}

/// A function that is looked up when it is needed for the first time.
///
/// What was found is kept, and also that it is missing. Otherwise every reading would look for the
/// file of the library again.
pub(crate) struct Function<F: 'static> {
    library: &'static str,
    name: &'static CStr,
    found: OnceLock<Option<F>>,
}

impl<F: Copy> Function<F> {
    /// For a `static`.
    ///
    /// # Safety
    ///
    /// `F` is the type of this function, as for [`Library::function`].
    pub(crate) const unsafe fn new(library: &'static str, name: &'static CStr) -> Self {
        Self {
            library,
            name,
            found: OnceLock::new(),
        }
    }

    /// `NotSupported` if this version of Windows does not have it.
    pub(crate) fn get(&self) -> Result<F, Why> {
        if let Some(known) = self.found.get() {
            return known.ok_or_else(missing);
        }
        let found = Library::open(self.library).and_then(|library| {
            // SAFETY: whoever made this value promised that the type is right.
            unsafe { library.function(self.name) }
        });
        match found {
            Ok(_) | Err(Why::NotSupported) => *self.found.get_or_init(|| found.ok()),
            // With more free memory, for example, it can work the next time.
            Err(_) => return found,
        }
        .ok_or_else(missing)
    }
}

impl<F> fmt::Debug for Function<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}!{:?}", self.library, self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::take_error_number;

    #[test]
    fn what_is_missing_is_remembered_and_still_has_its_number() {
        type CurrentProcess = unsafe extern "system" fn() -> u32;
        // SAFETY: this is the type of the function.
        let there =
            unsafe { Function::<CurrentProcess>::new("kernel32.dll", c"GetCurrentProcessId") };
        // SAFETY: there is no such function.
        let missing =
            unsafe { Function::<CurrentProcess>::new("kernel32.dll", c"GetCurrentTasklumenId") };
        for _ in 0..2 {
            // SAFETY: it has no conditions.
            assert_eq!(unsafe { there.get().unwrap()() }, std::process::id());
            take_error_number();
            assert_eq!(missing.get(), Err(Why::NotSupported));
            assert_eq!(take_error_number(), Some(0x8007_007F));
        }
        assert_eq!(missing.found.get(), Some(&None));
    }

    #[test]
    fn what_is_missing_is_not_supported() {
        type CurrentProcess = unsafe extern "system" fn() -> u32;
        let kernel = Library::open("kernel32.dll").unwrap();
        // SAFETY: this is the type of the function, and the other one does not exist.
        let (there, missing) = unsafe {
            (
                kernel.function::<CurrentProcess>(c"GetCurrentProcessId"),
                kernel.function::<CurrentProcess>(c"GetCurrentTasklumenId"),
            )
        };
        // SAFETY: it has no conditions.
        assert_eq!(unsafe { there.unwrap()() }, std::process::id());
        assert_eq!(missing, Err(Why::NotSupported));
        let other = Library::open("tasklumen-missing.dll");
        assert_eq!(other.err(), Some(Why::NotSupported));
    }
}
