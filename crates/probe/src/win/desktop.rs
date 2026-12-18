//! The windows of other programs. Nothing here sends them a message, so none of them can make us
//! wait.

use super::{OrWhy, Process, text};
use crate::late::desktop::{behind_ghost, is_hung};
use std::{
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
};
use tasklumen_core::model::{Why, WindowFlags};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, PROPERTYKEY},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{
            Com::StructuredStorage::PropVariantToStringAlloc,
            Diagnostics::Debug::CheckRemoteDebuggerPresent, Threading::PROCESS_QUERY_INFORMATION,
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE, GetClassNameW,
                GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
                InternalGetWindowText, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{BOOL, w},
};

/// A window of any program. It can close at any time, and then every answer is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Window(HWND);

impl Window {
    /// All windows on the desktop, from the front to the back.
    pub(crate) fn all() -> Result<Vec<Self>, Why> {
        unsafe extern "system" fn found(window: HWND, list: LPARAM) -> BOOL {
            let list = std::ptr::with_exposed_provenance_mut::<Vec<Window>>(list.0.cast_unsigned());
            // SAFETY: it is the address of the list below. Nobody else uses it during the call.
            let list = unsafe { &mut *list };
            // A panic must not go on into Windows.
            catch_unwind(AssertUnwindSafe(|| list.push(Window(window))))
                .is_ok()
                .into()
        }
        let mut list = Vec::new();
        let address = LPARAM((&raw mut list).expose_provenance().cast_signed());
        // SAFETY: the function has the right type, and the list lives longer than the call.
        unsafe { EnumWindows(Some(found), address) }.or_why()?;
        Ok(list)
    }

    /// The one that the user works with. `None` for a moment while another one comes to the front.
    pub(crate) fn in_front() -> Option<Self> {
        // SAFETY: the function has no conditions.
        Self::real(unsafe { GetForegroundWindow() })
    }

    /// The next one below.
    pub(crate) fn below(self) -> Option<Self> {
        // SAFETY: a window that is gone gives an error.
        unsafe { GetWindow(self.0, GW_HWNDNEXT) }
            .ok()
            .and_then(Self::real)
    }

    fn real(window: HWND) -> Option<Self> {
        (!window.is_invalid()).then_some(Self(window))
    }

    pub(crate) fn raw(self) -> HWND {
        self.0
    }

    pub(crate) fn number(self) -> isize {
        self.0.0.expose_provenance().cast_signed()
    }

    pub(crate) fn pid(self) -> Option<u32> {
        let mut pid = 0;
        // SAFETY: Windows writes one number.
        let thread = unsafe { GetWindowThreadProcessId(self.0, Some(&mut pid)) };
        (thread != 0 && pid != 0).then_some(pid)
    }

    /// The name of the kind of window. Programs choose it.
    pub(crate) fn class(self) -> String {
        let mut room = [0; 256];
        // SAFETY: Windows writes no more than the room holds.
        unsafe { GetClassNameW(self.0, &mut room) };
        text(&room)
    }

    /// Windows keeps a copy of it. The program is not asked.
    pub(crate) fn title(self) -> String {
        let mut room = [0; 512];
        // SAFETY: Windows writes no more than the room holds.
        unsafe { InternalGetWindowText(self.0, &mut room) };
        text(&room)
    }

    /// Whether the user could see it if nothing covered it. Windows hides those of other desktops
    /// and of apps that sleep, although they say that they are visible.
    pub(crate) fn is_shown(self) -> bool {
        // SAFETY: the function has no conditions.
        if !unsafe { IsWindowVisible(self.0) }.as_bool() {
            return false;
        }
        let mut cloaked = 0_u32;
        // SAFETY: Windows writes one number of this size.
        let asked = unsafe {
            DwmGetWindowAttribute(
                self.0,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                mem::size_of::<u32>() as u32,
            )
        };
        asked.is_err() || cloaked == 0
    }

    pub(crate) fn flags(self) -> WindowFlags {
        // SAFETY: none of these has a condition. A window that is gone has no style and no owner.
        unsafe {
            let style = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            WindowFlags {
                tool: style & (WS_EX_TOOLWINDOW.0 as isize) != 0,
                owned: GetWindow(self.0, GW_OWNER).is_ok_and(|owner| !owner.is_invalid()),
                minimized: IsIconic(self.0).as_bool(),
            }
        }
    }

    /// Its program has not looked at its messages for some seconds.
    pub(crate) fn is_hung(self) -> bool {
        is_hung(self.0)
    }

    /// Windows hides a window that hangs, and shows a copy of it that belongs to Windows. This is
    /// the one behind the copy.
    pub(crate) fn behind_ghost(self) -> Option<Self> {
        behind_ghost(self.0).and_then(Self::real)
    }

    /// The process of the packaged app in this frame.
    pub(crate) fn app_in_frame(self) -> Option<u32> {
        let frame = self.pid();
        let mut last = None;
        // A frame has one or two of them.
        for _ in 0..8 {
            // SAFETY: the name ends with a zero, and a window that is gone gives an error.
            let next = unsafe {
                FindWindowExW(Some(self.0), last, w!("Windows.UI.Core.CoreWindow"), None)
            };
            let next = next.ok().and_then(Self::real)?;
            let pid = next.pid();
            if pid != frame {
                return pid;
            }
            last = Some(next.0);
        }
        None
    }

    /// The name that Windows groups windows on the taskbar by, if the program gave this one a name.
    /// The thread needs an [`super::Apartment`].
    pub(crate) fn app_id(self) -> Option<String> {
        const ID: PROPERTYKEY = PKEY_AppUserModel_ID;
        // SAFETY: COM is ready on this thread. The store goes away before this returns, and the new
        // text belongs to nobody yet.
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(self.0).ok()?;
            let value = store.GetValue(&ID).ok()?;
            if value.is_empty() {
                return None;
            }
            let words = PropVariantToStringAlloc(&value).ok()?;
            let words = super::ComMemory::own(words.0)?;
            let words = text(windows::core::PWSTR(words.raw().cast_mut()).as_wide());
            (!words.is_empty()).then_some(words)
        }
    }
}

/// Whether a debugger is attached to the process. Then it is normal that it does not respond.
pub(crate) fn is_debugged(pid: u32) -> Result<bool, Why> {
    let process = Process::open(pid, PROCESS_QUERY_INFORMATION).or_why()?;
    let mut debugged = BOOL::default();
    // SAFETY: the process is open, and Windows writes one value.
    unsafe { CheckRemoteDebuggerPresent(process.raw(), &mut debugged) }.or_why()?;
    Ok(debugged.as_bool())
}
