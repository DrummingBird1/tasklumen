//! The numbers that the tests change.

use crate::schema::{STEPS, Steps};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) steps: Steps,
    /// In seconds since 1970. A clock that shows an earlier time is wrong, because this program did
    /// not exist then.
    pub(crate) earliest: i64,
    /// So much the rows may take. Thirty days of a normal PC need a quarter of it.
    pub(crate) most_bytes: i64,
    /// So much stays free for everybody else on the drive.
    pub(crate) least_free: u64,
    /// For so long it tries to rename or delete a file that another program has open.
    pub(crate) patience: Duration,
    /// For so long it copies rows out of a damaged file.
    pub(crate) salvage: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: STEPS,
            // 2026-12-17
            earliest: 1_797_465_600,
            most_bytes: 64 << 20,
            least_free: 200 << 20,
            patience: Duration::from_secs(2),
            salvage: Duration::from_secs(5),
        }
    }
}
