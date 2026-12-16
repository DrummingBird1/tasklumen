// Added by the Tasklumen project; not part of the published crate. See vendor/README.md.

//! Software-first start, and recovery that does not depend on the graphics driver.
//!
//! Loading the hardware driver is most of a cold start, and one that hangs would keep the window
//! from opening. So a session starts on WARP, the software rasterizer that is part of Windows and
//! ready in a few milliseconds. Once a frame was presented, a thread of its own loads the driver,
//! and the hardware devices replace the software ones through the device recovery path. A session
//! that loses its device goes back to WARP and tries the driver again later.
//!
//! Not covered: part of a driver runs inside this process, so a crash there ends the process.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use parking_lot::Mutex;

use crate::{directx_devices::DirectXDevices, switches};

/// Waits before the driver is loaded: after the first frame, then after each failure in a row. A
/// failure is a lost device or a driver that does not load. A session that has used them all stays
/// on software rendering.
const LOAD_AFTER: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_secs(2),
    Duration::from_secs(15),
    Duration::from_secs(120),
];

/// A failure this long after the one before it counts as the first again.
const STABLE: Duration = Duration::from_secs(600);

/// What the windows of this process are drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Rendering {
    /// In software, until the graphics driver is loaded.
    Starting,
    /// On the graphics card.
    Hardware,
    /// In software: the graphics driver failed or did not load. It is tried again a few times.
    DriverFailed,
    /// In software: Windows offers no graphics card.
    NoGraphicsCard,
    /// In software, as asked for with [`set_software_only`].
    SoftwareOnly,
}

static RENDERING: AtomicU8 = AtomicU8::new(Rendering::Starting as u8);
static SOFTWARE_ONLY: AtomicBool = AtomicBool::new(false);

/// What the windows of this process are drawn with right now.
pub fn rendering() -> Rendering {
    let now = RENDERING.load(Ordering::Relaxed);
    [
        Rendering::Hardware,
        Rendering::DriverFailed,
        Rendering::NoGraphicsCard,
        Rendering::SoftwareOnly,
    ]
    .into_iter()
    .find(|rendering| *rendering as u8 == now)
    .unwrap_or(Rendering::Starting)
}

fn set_rendering(rendering: Rendering) {
    RENDERING.store(rendering as u8, Ordering::Relaxed);
}

/// Whether the graphics driver is never loaded. Call this before the graphics session is created,
/// which is earlier than the first window: later calls do not stop the first load.
pub fn set_software_only(only: bool) {
    SOFTWARE_ONLY.store(only, Ordering::Relaxed);
}

/// The state shared by a session, its renderers and the thread that loads the driver.
#[derive(Clone)]
pub(crate) struct SoftwareFirst(Arc<State>);

struct State {
    /// Set while the next presented frame should start loading the driver.
    load_after: Mutex<Option<Duration>>,
    /// Hardware devices waiting to replace the software ones.
    ready: Mutex<Option<DirectXDevices>>,
    /// Wakes the frame thread, which installs `ready`. It sleeps while no frame is requested.
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
    failures: Mutex<Failures>,
    /// One thread at a time loads the driver; one that hangs is never joined by a second.
    loading: AtomicBool,
}

#[derive(Default)]
struct Failures {
    in_a_row: usize,
    last: Option<Instant>,
}

impl Failures {
    /// Counts a failure at `now` and returns how long to wait before the driver is tried again.
    fn add(&mut self, now: Instant) -> Option<Duration> {
        if self
            .last
            .is_some_and(|last| now.duration_since(last) > STABLE)
        {
            self.in_a_row = 0;
        }
        self.in_a_row += 1;
        self.last = Some(now);
        LOAD_AFTER.get(self.in_a_row).copied()
    }
}

impl SoftwareFirst {
    /// The first devices of a session, and what replaces them later.
    pub(crate) fn start() -> Result<(DirectXDevices, Self)> {
        if !switches::driver_first() {
            match DirectXDevices::new_software() {
                Ok(devices) => {
                    let only = SOFTWARE_ONLY.load(Ordering::Relaxed);
                    set_rendering(if only {
                        Rendering::SoftwareOnly
                    } else {
                        Rendering::Starting
                    });
                    let first = switches::load_delay().unwrap_or(LOAD_AFTER[0]);
                    return Ok((devices, Self::new((!only).then_some(first))));
                }
                Err(error) => log::error!("software rendering is not available: {error:#}"),
            }
        }
        let devices = DirectXDevices::new()?;
        set_rendering(Rendering::Hardware);
        Ok((devices, Self::new(None)))
    }

    /// `load_after`: how long after the next frame the driver is loaded, if at all.
    fn new(load_after: Option<Duration>) -> Self {
        Self(Arc::new(State {
            load_after: Mutex::new(load_after),
            ready: Mutex::new(None),
            wake: Mutex::new(None),
            failures: Mutex::new(Failures::default()),
            loading: AtomicBool::new(false),
        }))
    }

    /// Sets what wakes the frame thread once hardware devices are ready.
    pub(crate) fn on_ready(&self, wake: Box<dyn Fn() + Send>) {
        *self.0.wake.lock() = Some(wake);
    }

    /// Called after each successful present. Loading starts only then: it holds the loader lock
    /// for long stretches, which would delay the first frame.
    pub(crate) fn presented(&self) {
        let Some(delay) = self.0.load_after.lock().take() else {
            return;
        };
        if self.0.loading.swap(true, Ordering::AcqRel) {
            return;
        }
        let state = self.0.clone();
        let thread = std::thread::Builder::new().name("D3D11Upgrade".into());
        if let Err(error) = thread.spawn(move || state.load(delay)) {
            log::error!("staying on software rendering: {error:#}");
            self.0.loading.store(false, Ordering::Release);
        }
    }

    /// The hardware devices, once, when they are ready.
    pub(crate) fn take_ready(&self) -> Option<DirectXDevices> {
        let devices = self.0.ready.lock().take()?;
        set_rendering(Rendering::Hardware);
        Some(devices)
    }

    /// Software devices for a session that lost its own. The driver that just failed may fail or
    /// hang again; WARP cannot, so the window lives on while the driver is tried again later.
    pub(crate) fn replace_lost(&self) -> Result<DirectXDevices> {
        let devices = DirectXDevices::new_software()?;
        // Devices that became ready in the meantime come from the same failing driver.
        self.0.ready.lock().take();
        if !SOFTWARE_ONLY.load(Ordering::Relaxed) {
            set_rendering(Rendering::DriverFailed);
            let wait = self.0.failures.lock().add(Instant::now());
            if wait.is_none() {
                log::error!("the graphics driver keeps failing, staying on software rendering");
            }
            *self.0.load_after.lock() = wait;
        }
        Ok(devices)
    }
}

impl State {
    fn load(&self, mut delay: Duration) {
        loop {
            std::thread::sleep(delay);
            match DirectXDevices::new().and_then(switches::fail_load) {
                // The search goes on past a card that does not work and ends at the software
                // adapter of Windows. That is all there is without a card, and while a driver is
                // being installed.
                Ok(devices) if devices.is_software() => {
                    if devices.lists_graphics_card() {
                        log::error!("the graphics driver did not create a device");
                        set_rendering(Rendering::DriverFailed);
                    } else {
                        log::info!("no graphics card found");
                        set_rendering(Rendering::NoGraphicsCard);
                    }
                }
                Ok(devices) => {
                    switches::trace("hardware-ready");
                    *self.ready.lock() = Some(devices);
                    self.loading.store(false, Ordering::Release);
                    if let Some(wake) = self.wake.lock().as_ref() {
                        wake();
                    }
                    return;
                }
                Err(error) => {
                    log::error!("the graphics driver did not load: {error:#}");
                    set_rendering(Rendering::DriverFailed);
                }
            }
            switches::trace("load-failed");
            let Some(wait) = self.failures.lock().add(Instant::now()) else {
                log::info!("staying on software rendering");
                self.loading.store(false, Ordering::Release);
                return;
            };
            delay = wait;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Failures, LOAD_AFTER, STABLE};
    use std::time::{Duration, Instant};

    #[test]
    fn failures_in_a_row_wait_longer_and_then_stop() {
        let (mut failures, now) = (Failures::default(), Instant::now());
        assert_eq!(failures.add(now), Some(LOAD_AFTER[1]));
        assert_eq!(failures.add(now), Some(LOAD_AFTER[2]));
        assert_eq!(failures.add(now), Some(LOAD_AFTER[3]));
        assert_eq!(failures.add(now), None);
    }

    #[test]
    fn a_driver_that_worked_for_long_starts_over() {
        let (mut failures, now) = (Failures::default(), Instant::now());
        failures.add(now);
        failures.add(now);
        let later = now + STABLE + Duration::from_secs(1);
        assert_eq!(failures.add(later), Some(LOAD_AFTER[1]));
    }
}
