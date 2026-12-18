//! About windows that hang. Microsoft says little or nothing about these functions.

use super::Function;
use windows::{Win32::Foundation::HWND, core::BOOL};

/// `false` also if this version of Windows cannot say it.
pub(crate) fn is_hung(window: HWND) -> bool {
    type IsHung = unsafe extern "system" fn(HWND) -> BOOL;
    // SAFETY: this is the type of the function.
    static IS_HUNG: Function<IsHung> = unsafe { Function::new("user32.dll", c"IsHungAppWindow") };
    // SAFETY: the function has no conditions.
    IS_HUNG
        .get()
        .is_ok_and(|is_hung| unsafe { is_hung(window) }.as_bool())
}

/// The window that hangs, for the copy that Windows shows instead.
pub(crate) fn behind_ghost(ghost: HWND) -> Option<HWND> {
    type Behind = unsafe extern "system" fn(HWND) -> HWND;
    // SAFETY: this is the type of the function.
    static BEHIND: Function<Behind> =
        unsafe { Function::new("user32.dll", c"HungWindowFromGhostWindow") };
    // SAFETY: the function has no conditions.
    BEHIND.get().ok().map(|behind| unsafe { behind(ghost) })
}
