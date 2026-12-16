//! Runs the software-first module of `vendor/gpui-fast-d3d11` against fake graphics devices, so
//! that its timing and its threads can be tested on any system, without a graphics driver.
#![cfg(test)]

// Public in the crate it belongs to.
#[allow(unreachable_pub)]
#[path = "../../gpui-fast-d3d11/src/software_first.rs"]
mod software_first;

mod directx_devices {
    use std::{
        sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        thread,
        time::Duration,
    };

    /// How many times the driver was loaded.
    pub(crate) static LOADS: AtomicU64 = AtomicU64::new(0);
    /// While this is set, a load does not end.
    pub(crate) static HANGS: AtomicBool = AtomicBool::new(false);
    /// How many loads find only a software adapter before one finds the card.
    pub(crate) static WITHOUT_CARD: AtomicU64 = AtomicU64::new(0);
    /// Whether there is a card whose driver does not work, instead of no card.
    pub(crate) static BROKEN_DRIVER: AtomicBool = AtomicBool::new(false);
    /// Whether Windows has no software rasterizer.
    pub(crate) static NO_WARP: AtomicBool = AtomicBool::new(false);

    pub(crate) struct DirectXDevices {
        software: bool,
    }

    impl DirectXDevices {
        pub(crate) fn new() -> anyhow::Result<Self> {
            let load = LOADS.fetch_add(1, SeqCst) + 1;
            while HANGS.load(SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
            Ok(Self {
                software: load <= WITHOUT_CARD.load(SeqCst),
            })
        }

        pub(crate) fn new_software() -> anyhow::Result<Self> {
            anyhow::ensure!(!NO_WARP.load(SeqCst), "no software rasterizer");
            Ok(Self { software: true })
        }

        pub(crate) fn is_software(&self) -> bool {
            self.software
        }

        pub(crate) fn lists_graphics_card(&self) -> bool {
            !self.software || BROKEN_DRIVER.load(SeqCst)
        }
    }
}

mod switches {
    use std::time::Duration;

    pub(crate) fn driver_first() -> bool {
        false
    }
    pub(crate) fn load_delay() -> Option<Duration> {
        None
    }
    pub(crate) fn fail_load<T>(loaded: T) -> anyhow::Result<T> {
        Ok(loaded)
    }
    pub(crate) fn trace(_: &str) {}
}

use directx_devices::{BROKEN_DRIVER, HANGS, LOADS, NO_WARP, WITHOUT_CARD};
use parking_lot::{Mutex, MutexGuard};
use software_first::{Rendering, SoftwareFirst, rendering, set_software_only};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

/// The fake driver and `rendering()` are global, so the tests run one at a time. Each one ends
/// after the last load that it caused, because a thread left behind would disturb the next.
fn driver(loads_without_card: u64) -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let guard = ONE_AT_A_TIME.lock();
    LOADS.store(0, SeqCst);
    HANGS.store(false, SeqCst);
    WITHOUT_CARD.store(loads_without_card, SeqCst);
    BROKEN_DRIVER.store(false, SeqCst);
    NO_WARP.store(false, SeqCst);
    set_software_only(false);
    guard
}

fn wait(milliseconds: u64) {
    thread::sleep(Duration::from_millis(milliseconds));
}

/// Waits for as long as it takes, because a busy PC can hold up any thread. Returns the time.
fn wait_until(happened: impl Fn() -> bool) -> Duration {
    let start = Instant::now();
    while !happened() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "it never happened"
        );
        wait(1);
    }
    start.elapsed()
}

fn start() -> SoftwareFirst {
    let (devices, session) = SoftwareFirst::start().unwrap();
    assert!(devices.is_software());
    assert_eq!(rendering(), Rendering::Starting);
    session
}

/// The first wait after a failure is two seconds. On a busy PC the measurement can begin late.
const FIRST_WAIT: Duration = Duration::from_secs(1);

#[test]
fn the_driver_loads_once_and_only_after_the_first_frame() {
    let _driver = driver(0);
    HANGS.store(true, SeqCst);
    let (session, woken) = (start(), Arc::new(AtomicU64::new(0)));
    let count = woken.clone();
    session.on_ready(Box::new(move || {
        count.fetch_add(1, SeqCst);
    }));
    wait(60);
    assert_eq!(LOADS.load(SeqCst), 0, "nothing is loaded before a frame");
    for _ in 0..5 {
        session.presented();
    }
    wait_until(|| LOADS.load(SeqCst) > 0);
    assert!(
        session.take_ready().is_none(),
        "drawing does not wait for the driver"
    );
    HANGS.store(false, SeqCst);
    wait_until(|| woken.load(SeqCst) > 0);
    assert!(session.take_ready().is_some());
    assert_eq!(rendering(), Rendering::Hardware);
    wait(60);
    assert_eq!((LOADS.load(SeqCst), woken.load(SeqCst)), (1, 1));
    assert!(
        session.take_ready().is_none(),
        "the devices are handed over once"
    );
}

#[test]
fn without_a_software_rasterizer_the_driver_loads_at_once() {
    let _driver = driver(0);
    NO_WARP.store(true, SeqCst);
    let (devices, session) = SoftwareFirst::start().unwrap();
    assert!(!devices.is_software());
    assert_eq!(rendering(), Rendering::Hardware);
    session.presented();
    wait(60);
    assert_eq!(LOADS.load(SeqCst), 1, "there is nothing left to load");
    assert!(
        session.replace_lost().is_err(),
        "the caller has to load the driver again"
    );
}

#[test]
fn software_only_never_loads_the_driver() {
    let _driver = driver(0);
    set_software_only(true);
    let (devices, session) = SoftwareFirst::start().unwrap();
    assert!(devices.is_software());
    session.presented();
    assert!(session.replace_lost().unwrap().is_software());
    session.presented();
    wait(2200);
    assert_eq!(LOADS.load(SeqCst), 0);
    assert_eq!(rendering(), Rendering::SoftwareOnly);
}

#[test]
fn a_hanging_driver_gets_no_second_thread() {
    let _driver = driver(0);
    HANGS.store(true, SeqCst);
    let session = start();
    session.presented();
    wait_until(|| LOADS.load(SeqCst) == 1);
    // Asks for the driver again, two seconds after the next frame.
    session.replace_lost().unwrap();
    session.presented();
    wait(2300);
    assert_eq!(LOADS.load(SeqCst), 1);
    HANGS.store(false, SeqCst);
    wait_until(|| session.take_ready().is_some());
}

#[test]
fn a_card_that_is_missing_for_a_moment_is_found_later() {
    // As while Windows installs a driver.
    let _driver = driver(1);
    let session = start();
    session.presented();
    wait_until(|| rendering() == Rendering::NoGraphicsCard);
    assert!(session.take_ready().is_none());
    assert!(wait_until(|| session.take_ready().is_some()) > FIRST_WAIT);
    assert_eq!(LOADS.load(SeqCst), 2);
    assert_eq!(rendering(), Rendering::Hardware);
}

#[test]
fn a_card_whose_driver_does_not_work_is_not_called_missing() {
    let _driver = driver(1);
    BROKEN_DRIVER.store(true, SeqCst);
    let session = start();
    session.presented();
    wait_until(|| rendering() != Rendering::Starting);
    assert_eq!(rendering(), Rendering::DriverFailed);
    wait_until(|| session.take_ready().is_some());
}

#[test]
fn a_lost_device_is_replaced_by_software_at_once_and_by_the_card_later() {
    let _driver = driver(0);
    let session = start();
    session.presented();
    wait_until(|| session.take_ready().is_some());
    // The thread says that it is done right after it has handed the devices over.
    wait(60);
    assert!(session.replace_lost().unwrap().is_software());
    assert_eq!(rendering(), Rendering::DriverFailed);
    session.presented();
    assert!(wait_until(|| session.take_ready().is_some()) > FIRST_WAIT);
    assert_eq!(rendering(), Rendering::Hardware);
}
