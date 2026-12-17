//! The three clocks of the probe.

use std::{sync::LazyLock, time::Duration};
use tasklumen_core::model::Mono;
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        SystemInformation::GetSystemTimePreciseAsFileTime,
        WindowsProgramming::QueryUnbiasedInterruptTime,
    },
};

/// Where the runtime of the probe gets the time from. A test has a clock of its own, so that it does
/// not depend on how fast the PC is.
#[derive(Clone, Debug, Default)]
pub(crate) enum Clock {
    #[default]
    Windows,
    #[cfg(test)]
    Test(std::sync::Arc<TestClock>),
}

impl Clock {
    /// See [`now`].
    pub(crate) fn now(&self) -> Mono {
        match self {
            Self::Windows => now(),
            #[cfg(test)]
            Self::Test(clock) => Mono(clock.now.load(std::sync::atomic::Ordering::Relaxed)),
        }
    }

    /// See [`awake`].
    pub(crate) fn awake(&self) -> Duration {
        match self {
            Self::Windows => awake(),
            #[cfg(test)]
            Self::Test(clock) => {
                Duration::from_millis(clock.awake.load(std::sync::atomic::Ordering::Relaxed))
            }
        }
    }

    /// [`Self::now`] and [`Self::awake`] at the same moment.
    ///
    /// On a busy PC, the thread can lose the processor for seconds between two calls. That must not
    /// look as if one of the clocks had stood still, so it tries again.
    pub(crate) fn both(&self) -> (Mono, Duration) {
        let mut tries = 0..5;
        loop {
            let (now, awake) = (self.now(), self.awake());
            let gap = self.now().since(now);
            if gap < Duration::from_millis(50) || tries.next().is_none() {
                return (now, awake);
            }
        }
    }
}

/// Stands still until the test moves it. In milliseconds.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct TestClock {
    now: std::sync::atomic::AtomicU64,
    awake: std::sync::atomic::AtomicU64,
}

#[cfg(test)]
impl TestClock {
    pub(crate) fn pass(&self, ms: u64) {
        self.now.fetch_add(ms, std::sync::atomic::Ordering::Relaxed);
        self.awake
            .fetch_add(ms, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn sleep(&self, ms: u64) {
        self.now.fetch_add(ms, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The time since Windows started, including sleep. It is the same for every process.
fn now() -> Mono {
    static PER_SECOND: LazyLock<u128> = LazyLock::new(|| {
        let mut rate = 0;
        // SAFETY: Windows writes one number into `rate`. It never fails since Windows XP, and the
        // number does not change while Windows runs.
        let _ = unsafe { QueryPerformanceFrequency(&mut rate) };
        u128::from(rate.unsigned_abs()).max(1)
    });
    let mut count = 0;
    // SAFETY: Windows writes one number into `count`. It never fails since Windows XP.
    let _ = unsafe { QueryPerformanceCounter(&mut count) };
    let ms = u128::from(count.unsigned_abs())
        .saturating_mul(1000)
        .div_euclid(*PER_SECOND);
    Mono(u64::try_from(ms).unwrap_or(u64::MAX))
}

/// How long the PC was awake since Windows started. If it falls behind [`now`], the PC slept.
fn awake() -> Duration {
    let mut units = 0;
    // SAFETY: Windows writes one number into `units`. It fails only without a place for it.
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut units) };
    Duration::from_nanos(units.saturating_mul(100))
}

/// The calendar in 100 ns units since 1601, UTC. The user can change it at any time.
pub(crate) fn calendar() -> u64 {
    // SAFETY: the function has no conditions.
    ticks(unsafe { GetSystemTimePreciseAsFileTime() })
}

/// A time or a duration of Windows in 100 ns units.
pub(crate) fn ticks(time: FILETIME) -> u64 {
    let [a, b, c, d] = time.dwLowDateTime.to_le_bytes();
    let [e, f, g, h] = time.dwHighDateTime.to_le_bytes();
    u64::from_le_bytes([a, b, c, d, e, f, g, h])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };
    use tasklumen_core::model::unix_seconds;

    #[test]
    fn the_clocks_go_at_the_same_speed() {
        let (start, start_awake) = Clock::Windows.both();
        thread::sleep(Duration::from_millis(200));
        let (end, end_awake) = Clock::Windows.both();
        let (time, time_awake) = (end.since(start), end_awake - start_awake);
        assert!(time >= Duration::from_millis(190), "{time:?}");
        // Some time can pass between the two clocks of a pair.
        assert!(
            time / 2 < time_awake && time_awake < time * 2,
            "{time_awake:?}"
        );
    }

    #[test]
    fn the_calendar_is_that_of_the_system() {
        let system = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert!(unix_seconds(calendar()).abs_diff(system.as_secs() as i64) <= 1);
        let time = FILETIME {
            dwLowDateTime: 2,
            dwHighDateTime: 1,
        };
        assert_eq!(ticks(time), (1 << 32) + 2);
    }
}
