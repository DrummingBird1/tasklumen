//! Tells a PC that slept from one that is only busy.
//!
//! On a busy PC the probe is late, and everything that it measured still counts. After sleep nothing
//! does: a rate over that time would mean nothing.

use crate::win::Clock;
use std::time::Duration;
use tasklumen_core::model::Mono;

pub(super) struct Sleep {
    /// Both clocks when they were looked at last.
    now: Mono,
    awake: Duration,
    /// When a sleep was noticed last.
    noticed: Option<Mono>,
}

impl Sleep {
    /// One clock goes on during sleep, and the other one stands still. Less than this is nothing.
    const LEAST: Duration = Duration::from_secs(1);
    /// Windows reports it a little later than the clocks show it. That is not a second sleep.
    const REPORT: Duration = Duration::from_secs(5);

    pub(super) fn new(clock: &Clock) -> Self {
        let (now, awake) = clock.both();
        Self {
            now,
            awake,
            noticed: None,
        }
    }

    /// When the PC woke up, if it slept since the last call. `reported`: Windows says so.
    pub(super) fn over(&mut self, clock: &Clock, reported: bool) -> Option<Mono> {
        let (now, awake) = clock.both();
        let asleep = now
            .since(self.now)
            .saturating_sub(awake.saturating_sub(self.awake));
        (self.now, self.awake) = (now, awake);
        let known = self
            .noticed
            .is_some_and(|noticed| now.since(noticed) < Self::REPORT);
        let slept = asleep > Self::LEAST || (reported && !known);
        slept.then(|| *self.noticed.insert(now))
    }
}
