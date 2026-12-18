//! What Windows gives out and wants back.
//!
//! Each of these types gives it back at its end, so that no way out of a function can forget it.

use crate::late::Function;
use std::{ffi::c_void, ptr::NonNull};
use windows::{
    Wdk::Graphics::Direct3D::{D3DKMT_CLOSEADAPTER, D3DKMTCloseAdapter},
    Win32::{
        Foundation::{HANDLE, HWND},
        Graphics::Gdi::{DeleteObject, HGDIOBJ},
        NetworkManagement::IpHelper::FreeMibTable,
        System::{
            Com::CoTaskMemFree,
            EventLog::EVT_HANDLE,
            Performance::PDH_HQUERY,
            Power::{
                HPOWERNOTIFY, UnregisterPowerSettingNotification,
                UnregisterSuspendResumeNotification,
            },
            RemoteDesktop::{
                WTS_TYPE_CLASS, WTSFreeMemory, WTSFreeMemoryExW, WTSUnRegisterSessionNotification,
            },
            Services::{CloseServiceHandle, SC_HANDLE},
        },
        UI::WindowsAndMessaging::{HDEVNOTIFY, UnregisterDeviceNotification},
    },
    core::BOOL,
};

/// Makes a type for a handle or a number: its name, what Windows calls it, and how it is given
/// back.
macro_rules! owned {
    ($(#[$doc:meta])* $name:ident($raw:ty), |$handle:ident| $give_back:block) => {
        $(#[$doc])*
        #[derive(Debug)]
        pub(crate) struct $name($raw);

        impl $name {
            /// # Safety
            ///
            /// `raw` comes from Windows and is still valid, and nobody else gives it back.
            pub(crate) unsafe fn own(raw: $raw) -> Self {
                Self(raw)
            }

            /// Valid only as long as `self` lives.
            #[allow(dead_code, reason = "some only have to live")]
            pub(crate) fn raw(&self) -> $raw {
                self.0
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                let $handle = self.0;
                $give_back
            }
        }
    };
}
pub(crate) use owned;

/// The same for memory with a `T` in it, or with a list that begins with a `T`.
macro_rules! owned_memory {
    ($(#[$doc:meta])* $name:ident, |$memory:ident| $give_back:block) => {
        $(#[$doc])*
        #[derive(Debug)]
        pub(crate) struct $name<T>(NonNull<T>);

        impl<T> $name<T> {
            /// `None` if it points to nothing.
            ///
            /// # Safety
            ///
            /// If `raw` points to something, Windows gave it out as memory of this kind, and nobody
            /// else gives it back.
            pub(crate) unsafe fn own(raw: *mut T) -> Option<Self> {
                NonNull::new(raw).map(Self)
            }

            /// Valid only as long as `self` lives.
            #[allow(dead_code, reason = "some only have to live")]
            pub(crate) fn raw(&self) -> *const T {
                self.0.as_ptr()
            }
        }

        impl<T> Drop for $name<T> {
            fn drop(&mut self) {
                let $memory: *mut c_void = self.0.as_ptr().cast();
                $give_back
            }
        }
    };
}

owned! {
    /// A service, or the list of all services.
    ServiceHandle(SC_HANDLE), |service| {
        // SAFETY: the handle is open and belongs only to this value.
        let closed = unsafe { CloseServiceHandle(service) };
        debug_assert!(closed.is_ok(), "{closed:?}");
    }
}

owned! {
    /// A query for performance counters. The counters in it end with it.
    PdhQuery(PDH_HQUERY), |query| {
        type Close = unsafe extern "system" fn(PDH_HQUERY) -> u32;
        // SAFETY: this is the type of the function.
        static CLOSE: Function<Close> = unsafe { Function::new("pdh.dll", c"PdhCloseQuery") };
        if let Ok(close) = CLOSE.get() {
            // SAFETY: the query is open and belongs only to this value.
            unsafe { close(query) };
        }
    }
}

owned! {
    /// A session of the Restart Manager.
    RestartSession(u32), |session| {
        type End = unsafe extern "system" fn(u32) -> u32;
        // SAFETY: this is the type of the function.
        static END: Function<End> = unsafe { Function::new("rstrtmgr.dll", c"RmEndSession") };
        if let Ok(end) = END.get() {
            // SAFETY: the session is open and belongs only to this value.
            unsafe { end(session) };
        }
    }
}

owned! {
    /// An event, a query, a subscription, or anything else of the event log.
    EventLogHandle(EVT_HANDLE), |handle| {
        type Close = unsafe extern "system" fn(EVT_HANDLE) -> BOOL;
        // SAFETY: this is the type of the function.
        static CLOSE: Function<Close> = unsafe { Function::new("wevtapi.dll", c"EvtClose") };
        if let Ok(close) = CLOSE.get() {
            // SAFETY: the handle is open and belongs only to this value.
            let closed = unsafe { close(handle) };
            debug_assert!(closed.as_bool());
        }
    }
}

owned! {
    /// A bitmap or another thing to draw with, which is not selected into anything any more.
    GdiObject(HGDIOBJ), |object| {
        // SAFETY: the handle is valid and belongs only to this value.
        let deleted = unsafe { DeleteObject(object) };
        debug_assert!(deleted.as_bool());
    }
}

owned! {
    /// A graphics card, opened to ask the kernel about it.
    GpuAdapter(u32), |adapter| {
        let close = D3DKMT_CLOSEADAPTER { hAdapter: adapter };
        // SAFETY: the number is valid and belongs only to this value. Windows reads `close` during
        // the call.
        let closed = unsafe { D3DKMTCloseAdapter(&close) };
        debug_assert!(closed.is_ok(), "{closed:?}");
    }
}

owned! {
    /// A connection to the service for Wi-Fi.
    WlanClient(HANDLE), |client| {
        type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
        // SAFETY: this is the type of the function.
        static CLOSE: Function<Close> = unsafe { Function::new("wlanapi.dll", c"WlanCloseHandle") };
        if let Ok(close) = CLOSE.get() {
            // SAFETY: the handle is open and belongs only to this value. The second value has to be
            // null.
            unsafe { close(client, std::ptr::null()) };
        }
    }
}

owned! {
    /// A window gets a message when a device arrives or leaves.
    DeviceReports(HDEVNOTIFY), |registration| {
        // SAFETY: the registration is valid and belongs only to this value.
        let ended = unsafe { UnregisterDeviceNotification(registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}

owned! {
    /// A window gets a message when a setting or a state of the power management changes.
    PowerSettingReports(HPOWERNOTIFY), |registration| {
        // SAFETY: the registration is valid and belongs only to this value.
        let ended = unsafe { UnregisterPowerSettingNotification(registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}

owned! {
    /// A window gets a message when the PC goes to sleep and when it wakes up.
    SleepReports(HPOWERNOTIFY), |registration| {
        // SAFETY: the registration is valid and belongs only to this value.
        let ended = unsafe { UnregisterSuspendResumeNotification(registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}

owned! {
    /// This window gets a message when somebody signs in or out, or locks the PC. It has to end
    /// before the window does.
    SessionReports(HWND), |window| {
        // SAFETY: the window was registered, and only this value ends that.
        let ended = unsafe { WTSUnRegisterSessionNotification(window) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}

owned_memory! {
    /// A table of network adapters, addresses or routes.
    MibTable, |table| {
        // SAFETY: the table is valid and belongs only to this value.
        unsafe { FreeMibTable(table) };
    }
}

owned_memory! {
    /// An answer about a session of this PC. For a list, see [`WtsList`].
    WtsMemory, |memory| {
        // SAFETY: the memory is valid and belongs only to this value.
        unsafe { WTSFreeMemory(memory) };
    }
}

owned_memory! {
    /// An answer of the service for Wi-Fi.
    WlanMemory, |memory| {
        type Free = unsafe extern "system" fn(*const c_void);
        // SAFETY: this is the type of the function.
        static FREE: Function<Free> = unsafe { Function::new("wlanapi.dll", c"WlanFreeMemory") };
        if let Ok(free) = FREE.get() {
            // SAFETY: the memory is valid and belongs only to this value.
            unsafe { free(memory) };
        }
    }
}

owned_memory! {
    /// Memory of COM.
    ComMemory, |memory| {
        // SAFETY: the memory is valid and belongs only to this value.
        unsafe { CoTaskMemFree(Some(memory)) };
    }
}

/// A list of sessions or processes from one of the newer functions, whose entries point to more
/// memory.
#[derive(Debug)]
pub(crate) struct WtsList<T> {
    class: WTS_TYPE_CLASS,
    first: NonNull<T>,
    count: u32,
}

impl<T> WtsList<T> {
    /// `None` if it points to nothing.
    ///
    /// # Safety
    ///
    /// If `first` points to something, Windows gave it out as a list of `count` entries of this
    /// class, `T` is the type of an entry, and nobody else gives the list back.
    pub(crate) unsafe fn own(class: WTS_TYPE_CLASS, first: *mut T, count: u32) -> Option<Self> {
        let first = NonNull::new(first)?;
        Some(Self {
            class,
            first,
            count,
        })
    }

    pub(crate) fn rows(&self) -> &[T] {
        // SAFETY: whoever made this value promised that the list has this many entries. It lives as
        // long as `self`, and nobody writes into it.
        unsafe { std::slice::from_raw_parts(self.first.as_ptr(), self.count as usize) }
    }
}

impl<T> Drop for WtsList<T> {
    fn drop(&mut self) {
        // SAFETY: the list is valid, belongs only to this value, and has this class and length.
        let freed = unsafe { WTSFreeMemoryExW(self.class, self.first.as_ptr().cast(), self.count) };
        debug_assert!(freed.is_ok(), "{freed:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, ptr::null_mut};
    use windows::Win32::{
        Graphics::Gdi::CreateBitmap,
        NetworkManagement::IpHelper::{GetIfTable2, MIB_IF_TABLE2},
        System::{
            Com::CoTaskMemAlloc,
            RemoteDesktop::{
                WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFO_1W, WTSEnumerateSessionsExW,
                WTSTypeSessionInfoLevel1,
            },
            Services::{OpenSCManagerW, SC_MANAGER_CONNECT},
        },
    };

    thread_local! {
        static GIVEN_BACK: Cell<Vec<u32>> = const { Cell::new(Vec::new()) };
    }

    fn note(number: u32) {
        let mut list = GIVEN_BACK.take();
        list.push(number);
        GIVEN_BACK.set(list);
    }

    owned! {
        /// Not from Windows.
        Number(u32), |number| { note(number); }
    }

    owned_memory! {
        /// Not from Windows either.
        Numbers, |memory| {
            // SAFETY: in this test it always points to a number on the stack.
            note(unsafe { *memory.cast::<u32>() });
        }
    }

    #[test]
    fn everything_is_given_back_once() {
        let mut number = 2_u32;
        {
            // SAFETY: the types give back nothing real.
            let (one, two, nothing) = unsafe {
                (
                    Number::own(1),
                    Numbers::own(&mut number),
                    Numbers::own(null_mut::<u32>()),
                )
            };
            assert_eq!(one.raw(), 1);
            assert!(nothing.is_none());
            assert!(two.is_some());
            assert!(GIVEN_BACK.take().is_empty());
        }
        assert_eq!(GIVEN_BACK.take(), [2, 1]);
    }

    /// The types check in debug builds that Windows took the thing back.
    #[test]
    fn windows_takes_back_what_it_gave() {
        // SAFETY: no pointer is passed, and the handle belongs to nobody yet.
        let services = unsafe {
            OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map(|handle| ServiceHandle::own(handle))
        };
        assert!(services.is_ok());

        // SAFETY: no pointer is passed, and the memory belongs to nobody yet.
        assert!(unsafe { ComMemory::own(CoTaskMemAlloc(8).cast::<u64>()) }.is_some());

        // SAFETY: a bitmap without content needs no pointer, and it belongs to nobody yet.
        let bitmap = unsafe { GdiObject::own(CreateBitmap(1, 1, 1, 32, None).into()) };
        assert!(!bitmap.raw().is_invalid());

        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        // SAFETY: Windows writes the address of a new table, which belongs to nobody yet.
        let table = unsafe {
            GetIfTable2(&mut table).ok().unwrap();
            MibTable::own(table)
        };
        // SAFETY: the table is valid.
        assert!(unsafe { (*table.unwrap().raw()).NumEntries } > 0);
    }

    #[test]
    fn a_list_of_sessions_has_as_many_rows_as_windows_says() {
        let (mut level, mut first, mut count) = (1, null_mut::<WTS_SESSION_INFO_1W>(), 0);
        // SAFETY: Windows writes the address of a new list and its length.
        let sessions = unsafe {
            let here = Some(WTS_CURRENT_SERVER_HANDLE);
            WTSEnumerateSessionsExW(here, &mut level, 0, &mut first, &mut count).unwrap();
            WtsList::own(WTSTypeSessionInfoLevel1, first, count).unwrap()
        };
        assert_eq!(sessions.rows().len(), count as usize);
        let own = crate::win::session_of(std::process::id()).unwrap();
        assert!(sessions.rows().iter().any(|row| row.SessionId == own));
    }
}
