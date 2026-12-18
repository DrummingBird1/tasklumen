//! When each step of a start was reached. Kept in memory; only `--startup-bench` prints it.

use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

/// The steps, in the order in which they are reached.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum Mark {
    Main,
    Platform,
    Run,
    Init,
    Attached,
    Window,
    View,
    FirstFrame,
    /// The first frame with the real list of processes, processor and memory (`contracts.md` 5.3).
    GateFrame,
}

const ALL: [Mark; 9] = [
    Mark::Main,
    Mark::Platform,
    Mark::Run,
    Mark::Init,
    Mark::Attached,
    Mark::Window,
    Mark::View,
    Mark::FirstFrame,
    Mark::GateFrame,
];

/// 100 ns units since Windows created this process; zero means not reached.
static REACHED: [AtomicU64; ALL.len()] = [const { AtomicU64::new(0) }; ALL.len()];

pub(crate) fn reached(mark: Mark) {
    if let Some(now) = since_creation() {
        // Only the first time counts.
        let _ = REACHED[mark as usize].compare_exchange(
            0,
            now.max(1),
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
}

pub(crate) fn was_reached(mark: Mark) -> bool {
    REACHED[mark as usize].load(Ordering::Relaxed) != 0
}

/// One line of JSON with milliseconds since the process was created; `null` for what was not
/// reached.
pub(crate) fn to_json(rendering: &str) -> Value {
    let steps: Map<_, _> = ALL
        .iter()
        .map(|mark| {
            let ticks = REACHED[*mark as usize].load(Ordering::Relaxed);
            let value = if ticks == 0 {
                Value::Null
            } else {
                json!(ticks as f64 / 10_000.)
            };
            (format!("{mark:?}"), value)
        })
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "arch": std::env::consts::ARCH,
        "rendering": rendering,
        "ms": steps,
    })
}

fn since_creation() -> Option<u64> {
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the handle of the current process is always valid, and the four pointers are valid
    // for the duration of the call.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .ok()?;
    // SAFETY: the function has no preconditions.
    let now = unsafe { GetSystemTimePreciseAsFileTime() };
    ticks(now).checked_sub(ticks(created))
}

#[cfg(test)]
mod tests {
    use super::{Mark, reached, to_json, was_reached};

    #[test]
    fn the_first_time_counts_and_missing_steps_are_null() {
        reached(Mark::Main);
        assert!(was_reached(Mark::Main));
        let first = to_json("Starting")["ms"]["Main"].clone();
        assert!(first.as_f64().unwrap() > 0.);
        reached(Mark::Main);
        assert_eq!(to_json("Starting")["ms"]["Main"], first);
        assert!(to_json("Starting")["ms"]["FirstFrame"].is_null());
    }
}
