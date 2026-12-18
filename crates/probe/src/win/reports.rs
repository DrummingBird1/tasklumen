//! Functions of ours that Windows calls when something changes.
//!
//! They run on threads of Windows, in the middle of its own work. So they may only take a note and
//! ring a bell, and they must not end their own registration.

use super::{OrWhy, ServiceHandle};
use crate::late::security::{unwatch_security, watch_security};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::null_mut,
};
use tasklumen_core::model::{PowerMode, Why};
use windows::Win32::{
    Foundation::{HANDLE, WIN32_ERROR},
    NetworkManagement::IpHelper::{
        CancelMibChangeNotify2, MIB_IPFORWARD_ROW2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
        NotifyIpInterfaceChange, NotifyNetworkConnectivityHintChange, NotifyRouteChange2,
    },
    Networking::WinSock::{AF_UNSPEC, NL_NETWORK_CONNECTIVITY_HINT},
    System::{
        Power::{
            EFFECTIVE_POWER_MODE, EFFECTIVE_POWER_MODE_V2, EffectivePowerModeBalanced,
            EffectivePowerModeBatterySaver, EffectivePowerModeBetterBattery,
            EffectivePowerModeGameMode, EffectivePowerModeHighPerformance,
            EffectivePowerModeMaxPerformance, EffectivePowerModeMixedReality,
            PowerRegisterForEffectivePowerModeNotifications,
            PowerUnregisterFromEffectivePowerModeNotifications,
        },
        Services::{
            PSC_NOTIFICATION_REGISTRATION, SC_EVENT_TYPE, SubscribeServiceChangeNotifications,
            UnsubscribeServiceChangeNotifications,
        },
    },
};

/// The function of ours. Windows gets its address, so it stays where it is until nobody can call it
/// any more.
#[derive(Debug)]
struct Receiver<A>(*mut Function<A>);

type Function<A> = Box<dyn Fn(A) + Send + Sync>;

impl<A> Receiver<A> {
    fn new(function: impl Fn(A) + Send + Sync + 'static) -> Self {
        Self(Box::into_raw(Box::new(Box::new(function))))
    }

    fn address(&self) -> *const c_void {
        self.0.cast_const().cast()
    }

    /// Calls the function that [`Self::address`] stands for.
    ///
    /// # Safety
    ///
    /// `address` comes from a receiver for the same type, and that was not freed yet.
    unsafe fn call(address: *const c_void, argument: A) {
        // SAFETY: the caller promises that the function is still there.
        let function = unsafe { &*address.cast::<Function<A>>() };
        // A panic must not go on into Windows.
        if catch_unwind(AssertUnwindSafe(|| function(argument))).is_err() {
            log::error!("a report of Windows was lost because of a mistake");
        }
    }

    /// # Safety
    ///
    /// Windows does not know the address any more, and no call still runs.
    unsafe fn free(&self) {
        // SAFETY: the address comes from a box, and the caller promises that nobody uses it.
        drop(unsafe { Box::from_raw(self.0) });
    }
}

/// Windows reports a change in the network until this is dropped.
#[derive(Debug)]
pub(crate) struct NetworkReports {
    registration: HANDLE,
    receiver: Receiver<()>,
}

impl NetworkReports {
    /// An adapter or an address of it.
    pub(crate) fn of_adapters(report: impl Fn() + Send + Sync + 'static) -> Result<Self, Why> {
        unsafe extern "system" fn changed(
            receiver: *const c_void,
            _: *const MIB_IPINTERFACE_ROW,
            _: MIB_NOTIFICATION_TYPE,
        ) {
            // SAFETY: it is the address below, and it is valid as long as Windows calls this.
            unsafe { Receiver::call(receiver, ()) };
        }
        Self::register(report, |receiver, registration| {
            // SAFETY: the types fit together, and `register` keeps the receiver alive. Windows
            // writes one handle.
            unsafe {
                NotifyIpInterfaceChange(
                    AF_UNSPEC,
                    Some(changed),
                    Some(receiver),
                    false.into(),
                    registration,
                )
            }
        })
    }

    /// Which adapter leads where.
    pub(crate) fn of_routes(report: impl Fn() + Send + Sync + 'static) -> Result<Self, Why> {
        unsafe extern "system" fn changed(
            receiver: *const c_void,
            _: *const MIB_IPFORWARD_ROW2,
            _: MIB_NOTIFICATION_TYPE,
        ) {
            // SAFETY: it is the address below, and it is valid as long as Windows calls this.
            unsafe { Receiver::call(receiver, ()) };
        }
        Self::register(report, |receiver, registration| {
            // SAFETY: as above.
            unsafe {
                NotifyRouteChange2(
                    AF_UNSPEC,
                    Some(changed),
                    receiver,
                    false.into(),
                    registration,
                )
            }
        })
    }

    /// Whether the internet can be reached, and what it costs.
    pub(crate) fn of_internet(report: impl Fn() + Send + Sync + 'static) -> Result<Self, Why> {
        unsafe extern "system" fn changed(
            receiver: *const c_void,
            _: NL_NETWORK_CONNECTIVITY_HINT,
        ) {
            // SAFETY: it is the address below, and it is valid as long as Windows calls this.
            unsafe { Receiver::call(receiver, ()) };
        }
        Self::register(report, |receiver, registration| {
            // SAFETY: as above.
            unsafe {
                NotifyNetworkConnectivityHintChange(
                    Some(changed),
                    Some(receiver),
                    false.into(),
                    registration,
                )
            }
        })
    }

    fn register(
        report: impl Fn() + Send + Sync + 'static,
        begin: impl FnOnce(*const c_void, &mut HANDLE) -> WIN32_ERROR,
    ) -> Result<Self, Why> {
        let receiver = Receiver::new(move |()| report());
        let mut registration = HANDLE::default();
        match begin(receiver.address(), &mut registration).or_why() {
            Ok(()) => Ok(Self {
                registration,
                receiver,
            }),
            Err(why) => {
                // SAFETY: there is no registration, so nobody calls it.
                unsafe { receiver.free() };
                Err(why)
            }
        }
    }
}

impl Drop for NetworkReports {
    fn drop(&mut self) {
        // SAFETY: the registration is valid and belongs only to this value.
        let ended = unsafe { CancelMibChangeNotify2(self.registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
        if ended.is_ok() {
            // SAFETY: Windows has waited for the calls that still ran, and there are no new ones.
            unsafe { self.receiver.free() };
        }
    }
}

/// Windows reports a change of a service, or of the list of all services, until this is dropped.
#[derive(Debug)]
pub(crate) struct ServiceReports {
    registration: PSC_NOTIFICATION_REGISTRATION,
    /// Open until the registration has ended.
    _service: ServiceHandle,
}

impl ServiceReports {
    /// `what` decides which kind of handle and which rights are needed.
    ///
    /// The function is never dropped, because Microsoft does not say whether it can still run after
    /// the registration has ended. So it should not keep much alive.
    pub(crate) fn of(
        service: ServiceHandle,
        what: SC_EVENT_TYPE,
        report: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, Why> {
        unsafe extern "system" fn changed(_: u32, receiver: *const c_void) {
            // SAFETY: it is the address below, which stays valid for ever.
            unsafe { Receiver::call(receiver, ()) };
        }
        let receiver = Receiver::new(move |()| report());
        let mut registration = PSC_NOTIFICATION_REGISTRATION::default();
        let address = Some(receiver.address());
        // SAFETY: the handle is open, the types fit together, and the receiver is never dropped
        // after a success. Windows writes one number.
        let begun = unsafe {
            SubscribeServiceChangeNotifications(
                service.raw(),
                what,
                Some(changed),
                address,
                &mut registration,
            )
        };
        match WIN32_ERROR(begun).or_why() {
            Ok(()) => Ok(Self {
                registration,
                _service: service,
            }),
            Err(why) => {
                // SAFETY: there is no registration, so nobody calls it.
                unsafe { receiver.free() };
                Err(why)
            }
        }
    }
}

impl Drop for ServiceReports {
    fn drop(&mut self) {
        // SAFETY: the registration is valid and belongs only to this value.
        unsafe { UnsubscribeServiceChangeNotifications(self.registration) };
    }
}

/// Windows reports a change of the programs that protect the PC, until this is dropped.
#[derive(Debug)]
pub(crate) struct SecurityReports(HANDLE);

impl SecurityReports {
    /// The function is never dropped, because Microsoft does not say whether it can still run after
    /// the registration has ended. So it should not keep much alive.
    pub(crate) fn of(report: impl Fn() + Send + Sync + 'static) -> Result<Self, Why> {
        unsafe extern "system" fn changed(receiver: *mut c_void) -> u32 {
            // SAFETY: it is the address below, which stays valid for ever.
            unsafe { Receiver::call(receiver, ()) };
            0
        }
        let receiver = Receiver::new(move |()| report());
        // SAFETY: the types fit together, and the receiver is never dropped after a success.
        let begun = unsafe { watch_security(changed, receiver.address().cast_mut()) };
        if begun.is_err() {
            // SAFETY: there is no registration, so nobody calls it.
            unsafe { receiver.free() };
        }
        begun.map(Self)
    }
}

impl Drop for SecurityReports {
    fn drop(&mut self) {
        // SAFETY: the registration is valid and belongs only to this value.
        unsafe { unwatch_security(self.0) };
    }
}

/// Windows reports the power mode, at once and after each change, until this is dropped.
#[derive(Debug)]
pub(crate) struct PowerModeReports {
    registration: *const c_void,
    receiver: Receiver<PowerMode>,
}

impl PowerModeReports {
    pub(crate) fn register(
        report: impl Fn(PowerMode) + Send + Sync + 'static,
    ) -> Result<Self, Why> {
        unsafe extern "system" fn changed(mode: EFFECTIVE_POWER_MODE, receiver: *const c_void) {
            // A newer version of Windows can have one that nobody knows here.
            if let Some(mode) = power_mode(mode) {
                // SAFETY: it is the address below, and it is valid as long as Windows calls this.
                unsafe { Receiver::call(receiver, mode) };
            }
        }
        let receiver = Receiver::new(report);
        let mut registration = null_mut();
        // SAFETY: the types fit together, and the receiver lives as long as the registration.
        // Windows writes one address.
        let begun = unsafe {
            PowerRegisterForEffectivePowerModeNotifications(
                EFFECTIVE_POWER_MODE_V2,
                Some(changed),
                Some(receiver.address()),
                &mut registration,
            )
        };
        match begun.or_why() {
            Ok(()) => Ok(Self {
                registration,
                receiver,
            }),
            Err(why) => {
                // SAFETY: there is no registration, so nobody calls it.
                unsafe { receiver.free() };
                Err(why)
            }
        }
    }
}

impl Drop for PowerModeReports {
    fn drop(&mut self) {
        // SAFETY: the registration is valid and belongs only to this value.
        let ended =
            unsafe { PowerUnregisterFromEffectivePowerModeNotifications(self.registration) };
        debug_assert!(ended.is_ok(), "{ended:?}");
        if ended.is_ok() {
            // SAFETY: Windows has waited for the calls that still ran, and there are no new ones.
            unsafe { self.receiver.free() };
        }
    }
}

fn power_mode(mode: EFFECTIVE_POWER_MODE) -> Option<PowerMode> {
    Some(match mode {
        m if m == EffectivePowerModeBatterySaver => PowerMode::Saver,
        m if m == EffectivePowerModeBetterBattery => PowerMode::BetterBattery,
        m if m == EffectivePowerModeBalanced => PowerMode::Balanced,
        m if m == EffectivePowerModeHighPerformance => PowerMode::HighPerformance,
        m if m == EffectivePowerModeMaxPerformance => PowerMode::MaxPerformance,
        m if m == EffectivePowerModeGameMode => PowerMode::Game,
        m if m == EffectivePowerModeMixedReality => PowerMode::MixedReality,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };
    use windows::Win32::System::Services::{
        OpenSCManagerW, SC_EVENT_DATABASE_CHANGE, SC_MANAGER_ENUMERATE_SERVICE,
    };

    #[test]
    fn the_power_mode_comes_at_once() {
        let (sender, modes) = mpsc::channel();
        let reports = PowerModeReports::register(move |mode| {
            let _ = sender.send(mode);
        });
        assert!(modes.recv_timeout(Duration::from_secs(20)).is_ok());
        drop(reports.unwrap());
        // The function is gone with the registration.
        assert!(modes.recv().is_err());
    }

    #[test]
    fn the_function_lives_as_long_as_it_can_be_called() {
        let held = Arc::new(());
        let reports = [
            NetworkReports::of_adapters,
            NetworkReports::of_routes,
            NetworkReports::of_internet,
        ]
        .map(|register| {
            let held = held.clone();
            register(move || {
                let _ = &held;
            })
            .unwrap()
        });
        assert_eq!(Arc::strong_count(&held), 4);
        drop(reports);
        assert_eq!(Arc::strong_count(&held), 1);

        // SAFETY: no pointer is passed, and the handle belongs to nobody yet.
        let services = unsafe {
            ServiceHandle::own(OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE).unwrap())
        };
        assert!(ServiceReports::of(services, SC_EVENT_DATABASE_CHANGE, || {}).is_ok());
    }

    #[test]
    fn a_mistake_in_a_report_stays_here() {
        let receiver = Receiver::new(|fails: bool| assert!(!fails, "a test"));
        for fails in [true, false] {
            // SAFETY: the receiver is still there.
            unsafe { Receiver::call(receiver.address(), fails) };
        }
        // SAFETY: nobody calls it any more.
        unsafe { receiver.free() };
    }
}
