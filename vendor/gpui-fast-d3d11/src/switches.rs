// Added by the Tasklumen project; not part of the published crate. See vendor/README.md.

//! Switches for tests and measurements, read from the environment. They exist only with the
//! `fault-switches` feature, so a released program cannot be steered by them.

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

fn value(name: &str) -> Option<String> {
    if cfg!(feature = "fault-switches") {
        std::env::var(name).ok()
    } else {
        None
    }
}

fn number(name: &str) -> Option<u64> {
    value(name)?.parse().ok()
}

/// TASKLUMEN_GPU_DRIVER_FIRST: start and recover as the published crate does.
pub(crate) fn driver_first() -> bool {
    value("TASKLUMEN_GPU_DRIVER_FIRST").is_some()
}

/// TASKLUMEN_GPU_LOAD_DELAY: milliseconds between the first frame and loading the driver.
pub(crate) fn load_delay() -> Option<Duration> {
    number("TASKLUMEN_GPU_LOAD_DELAY").map(Duration::from_millis)
}

/// TASKLUMEN_GPU_FAIL_LOADS: how many loads of the driver fail before one works.
pub(crate) fn fail_load<T>(loaded: T) -> anyhow::Result<T> {
    static LOADS: AtomicU64 = AtomicU64::new(0);
    let failing = number("TASKLUMEN_GPU_FAIL_LOADS").unwrap_or(0);
    anyhow::ensure!(
        LOADS.fetch_add(1, Ordering::Relaxed) >= failing,
        "a test asked for this failure"
    );
    Ok(loaded)
}

/// TASKLUMEN_GPU_LOSE_AFTER: pretend, once, that the device was lost this many milliseconds after
/// the first check.
pub(crate) fn pretend_lost() -> bool {
    static START: OnceLock<Instant> = OnceLock::new();
    static DONE: AtomicBool = AtomicBool::new(false);
    let start = START.get_or_init(Instant::now);
    number("TASKLUMEN_GPU_LOSE_AFTER")
        .is_some_and(|after| start.elapsed() >= Duration::from_millis(after))
        && !DONE.swap(true, Ordering::Relaxed)
}

/// TASKLUMEN_GPU_REBUILD_ALL: rebuild the window's composition even when the old device still
/// works, as after a real loss.
pub(crate) fn rebuild_composition() -> bool {
    value("TASKLUMEN_GPU_REBUILD_ALL").is_some()
}

/// TASKLUMEN_GPU_GAP: milliseconds added before the new device draws, so that a blank window
/// cannot hide between two screen refreshes.
pub(crate) fn stretch_gap() {
    if let Some(gap) = number("TASKLUMEN_GPU_GAP") {
        std::thread::sleep(Duration::from_millis(gap));
    }
}

/// TASKLUMEN_GPU_TRACE: appends "milliseconds since 1970, event" to this file.
pub(crate) fn trace(event: &str) {
    use std::io::Write as _;
    let Some(path) = value("TASKLUMEN_GPU_TRACE") else {
        return;
    };
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{now:.1} {event}");
    }
}
