//! Whether the clock of the PC can be believed. If it is wrong by two years, everything looks too old
//! to be kept.

use crate::schema::{Sql, note, set_note};
use rusqlite::Connection;

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

/// Knows what time it has to be, at least: the last one that it believed, and how long the PC ran
/// since then. A clock that says something else is believed only after a day of the same. Until then
/// nothing is deleted because of its age.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Guard {
    ok: Option<i64>,
    /// The earliest time at which the clock was far ahead, or behind. A PC with an empty battery
    /// starts with the same wrong time every morning, so that time gets no older.
    ahead: Option<i64>,
    behind: Option<i64>,
}

impl Guard {
    pub(super) fn read(db: &Connection) -> Sql<Self> {
        Ok(Self {
            ok: note(db, "clock_ok")?,
            ahead: note(db, "clock_ahead")?,
            behind: note(db, "clock_behind")?,
        })
    }

    pub(super) fn write(&self, db: &Connection) -> Sql<()> {
        set_note(db, "clock_ok", self.ok)?;
        set_note(db, "clock_ahead", self.ahead)?;
        set_note(db, "clock_behind", self.behind)
    }

    /// The PC ran for so many seconds since the last call, also asleep.
    pub(super) fn pass(&mut self, seconds: i64) {
        self.ok = self.ok.map(|ok| ok.saturating_add(seconds));
    }

    /// The time that the guard believes, which can be too early: while the PC is off nobody counts.
    pub(super) fn time(&self) -> Option<i64> {
        self.ok
    }

    pub(super) fn believes(&mut self, now: i64) -> bool {
        let Some(expected) = self.ok else {
            self.ok = Some(now);
            return true;
        };
        let first = if now > expected.saturating_add(DAY) {
            self.behind = None;
            &mut self.ahead
        } else if now < expected.saturating_sub(HOUR) {
            &mut self.behind
        } else {
            *self = Self::since(now);
            return true;
        };
        let first = *first.insert(first.map_or(now, |first| first.min(now)));
        let is_old_news = now.saturating_sub(first) >= DAY;
        if is_old_news {
            *self = Self::since(now);
        }
        is_old_news
    }

    fn since(now: i64) -> Self {
        Self {
            ok: Some(now),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_800_000_000;
    const YEARS: i64 = 730 * DAY;

    /// Looks at the clock every hour, like the store. The PC runs all the time. Returns the hours
    /// after which the clock was believed.
    fn run(guard: &mut Guard, clock: impl Fn(i64) -> i64, hours: i64) -> Vec<i64> {
        let mut believed = Vec::new();
        for hour in 0..hours {
            guard.pass(HOUR);
            if guard.believes(clock(START + hour * HOUR)) {
                believed.push(hour);
            }
        }
        believed
    }

    fn after_a_good_day() -> Guard {
        Guard::since(START - HOUR)
    }

    #[test]
    fn a_clock_that_is_wrong_for_a_while_changes_nothing() {
        let mut guard = after_a_good_day();
        let jumps = |now| {
            if now < START + 3 * HOUR {
                now + YEARS
            } else {
                now
            }
        };
        assert_eq!(run(&mut guard, jumps, 6), [3, 4, 5]);
        for back in [3 * HOUR, 3 * DAY] {
            let mut guard = after_a_good_day();
            let jumps = |now| {
                if now < START + 3 * HOUR {
                    now - back
                } else {
                    now
                }
            };
            assert_eq!(run(&mut guard, jumps, 6), [3, 4, 5]);
        }
    }

    #[test]
    fn a_clock_that_stays_is_right_after_a_day() {
        for jump in [YEARS, 40 * DAY, -3 * HOUR, -3 * DAY, -YEARS] {
            let mut guard = after_a_good_day();
            let believed = run(&mut guard, |now| now + jump, 30);
            assert_eq!(believed, (24..30).collect::<Vec<_>>(), "{jump}");
        }
        // The very first time was wrong.
        let mut guard = Guard::default();
        assert!(guard.believes(START + YEARS));
        assert_eq!(run(&mut guard, |now| now, 30), (24..30).collect::<Vec<_>>());
    }

    #[test]
    fn a_pc_with_an_empty_battery_is_never_believed_too_early() {
        // Every start is at the same wrong time. After some minutes the network sets the clock.
        let wrong = START - 400 * DAY;
        let mut guard = after_a_good_day();
        for day in 0..40 {
            let right = START + day * DAY;
            assert!(!guard.believes(wrong + 60), "{day}");
            guard.pass(HOUR);
            // It was off for most of the day. That can look like a clock that is ahead, and after
            // another day of that it is believed.
            guard.believes(right + HOUR);
        }
        assert!(guard.time().is_some_and(|time| time > START + 37 * DAY));
        assert!(!guard.believes(wrong + 60));
    }

    #[test]
    fn a_pc_that_was_off_for_weeks_keeps_its_rows_for_one_more_day() {
        for days in [3, 40] {
            let mut guard = after_a_good_day();
            let believed = run(&mut guard, |now| now + days * DAY, 26);
            assert_eq!(believed, [24, 25]);
        }
    }
}
