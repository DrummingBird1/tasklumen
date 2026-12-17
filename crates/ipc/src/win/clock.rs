//! The two clocks: one that only goes forward, and the date.

use crate::ids::Mono;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// The same clock for every program on the PC, so times from the app and from the service can be
/// compared.
pub fn now() -> Mono {
    static PER_SECOND: OnceLock<i64> = OnceLock::new();
    let per_second = *PER_SECOND.get_or_init(|| {
        let mut per_second = 0;
        // SAFETY: the number outlives the call. It cannot fail on Windows XP or later.
        let _ = unsafe { QueryPerformanceFrequency(&raw mut per_second) };
        per_second.max(1)
    });
    let mut count = 0;
    // SAFETY: as above.
    let _ = unsafe { QueryPerformanceCounter(&raw mut count) };
    // In 128 bits nothing can overflow.
    let milliseconds = i128::from(count)
        .saturating_mul(1000)
        .checked_div(i128::from(per_second))
        .unwrap_or(0);
    Mono(u64::try_from(milliseconds).unwrap_or(0))
}

/// Seconds since 1970, UTC. The user can change it.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| i64::try_from(time.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_counts_milliseconds() {
        let before = now();
        std::thread::sleep(Duration::from_millis(50));
        let passed = now().since(before);
        assert!(passed >= Duration::from_millis(49), "{passed:?}");
        assert!(passed < Duration::from_secs(30), "{passed:?}");
        // After 2026 and before the year 3000.
        assert!((1_767_000_000..32_503_000_000).contains(&unix_now()));
    }
}
