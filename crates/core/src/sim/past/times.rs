//! When the program ran in the days before the story, and when it measured nothing although it ran.

use crate::{
    history::{TIERS, TimeRange},
    sim::noise::Noise,
};

pub(super) const MINUTE: i64 = 60;
pub(super) const HOUR: i64 = 60 * MINUTE;
pub(super) const DAY: i64 = 24 * HOUR;

/// The oldest thing that a history keeps is this old.
const KEPT: i64 = TIERS[TIERS.len() - 1].kept_s as i64;

/// On this day, counted back from the story, nobody switched the PC on.
const AWAY: i64 = 10;

#[derive(Clone, Debug)]
pub(super) struct Times {
    /// When the program ran, the oldest first.
    pub(super) runs: Vec<TimeRange>,
    /// When it measured, the oldest first. Each of them lies in a run. In the rest of a run the PC
    /// slept, or the user had paused the history.
    pub(super) measured: Vec<TimeRange>,
}

/// A time in which the program ran, with those parts in which it measured nothing.
struct Run {
    time: TimeRange,
    holes: Vec<TimeRange>,
}

impl Times {
    /// `now` is when the story begins, and `since` when the program was started for it.
    pub(super) fn before(now: i64, since: i64, noise: Noise) -> Self {
        let first = now - KEPT;
        let today = now.div_euclid(DAY);
        let mut runs: Vec<Run> = Vec::new();
        for day in first.div_euclid(DAY)..=today {
            let dice = noise.of(day as u64);
            for mut run in used_on(day, today - day, dice) {
                // The PC was off for a few minutes before it was started the last time.
                run.time.start = run.time.start.max(first);
                run.time.end = run.time.end.min(since - 15 * MINUTE);
                if run.time.end - run.time.start < 30 * MINUTE {
                    continue;
                }
                let night = |before: &Run| range(before.time.end, run.time.start);
                // Whoever does not switch it off in the evening lets it sleep.
                let slept = |before: &&mut Run| {
                    let night = night(before);
                    night.end - night.start < 15 * HOUR && dice.at(20) < 0.3
                };
                if let Some(before) = runs.last_mut().filter(slept) {
                    before.holes.push(night(before));
                    before.holes.extend(run.holes);
                    before.time.end = run.time.end;
                } else {
                    runs.push(run);
                }
            }
        }
        let long_ago = |run: &&mut Run| {
            run.time.end < now - 4 * DAY && run.time.end - run.time.start > 6 * HOUR
        };
        if let Some(run) = runs.iter_mut().rev().find(long_ago) {
            // For two hours the user did not want to have anything in the history.
            let from = run.time.end - 4 * HOUR;
            run.holes.push(range(from, from + 2 * HOUR + 7 * MINUTE));
        }
        if since < now {
            runs.push(until_now(
                range(since.max(first), now),
                noise.named("today"),
            ));
        }
        Self {
            measured: runs.iter().flat_map(Run::measured).collect(),
            runs: runs.into_iter().map(|run| run.time).collect(),
        }
    }

    /// For how many seconds of this time something was measured.
    pub(super) fn covered(&self, time: TimeRange) -> i64 {
        let first = self.measured.partition_point(|part| part.end <= time.start);
        let parts = self.measured[first..].iter();
        let parts = parts.take_while(|part| part.start < time.end);
        parts.map(|part| overlap(*part, time)).sum()
    }

    /// The place of the first run that touches this time.
    pub(super) fn run_at(&self, time: TimeRange) -> Option<usize> {
        let place = self.runs.partition_point(|run| run.end <= time.start);
        (self.runs.get(place)?.start < time.end).then_some(place)
    }
}

impl Run {
    fn measured(&self) -> Vec<TimeRange> {
        let mut holes = self.holes.clone();
        holes.sort_by_key(|hole| hole.start);
        let mut parts = Vec::new();
        let mut from = self.time.start;
        for hole in holes {
            parts.push(range(from, hole.start.min(self.time.end)));
            from = from.max(hole.end);
        }
        parts.push(range(from, self.time.end));
        parts.retain(|part| part.end > part.start);
        parts
    }
}

/// What the user did with the PC on one day.
fn used_on(day: i64, ago: i64, dice: Noise) -> Vec<Run> {
    let between = |place, from: f64, to: f64| {
        day * DAY + (dice.between(place, from, to) * HOUR as f64) as i64
    };
    let run = |start, end| Run {
        time: range(start, end),
        holes: Vec::new(),
    };
    if ago == AWAY {
        return Vec::new();
    }
    if is_weekend(day) {
        let run = run(between(0, 9.5, 11.7), between(1, 15.0, 23.4));
        return if dice.at(2) < 0.8 {
            vec![run]
        } else {
            Vec::new()
        };
    }
    let begins = between(0, 7.6, 9.3);
    let mut runs = if dice.at(3) < 0.4 {
        // At work, and once more in the evening.
        let evening = run(between(4, 19.6, 20.4), between(5, 22.0, 23.4));
        vec![run(begins, between(1, 17.0, 18.0)), evening]
    } else {
        vec![run(begins, between(1, 17.2, 22.9))]
    };
    if dice.at(6) < 0.75 {
        // At lunch the PC sleeps.
        let lunch = between(7, 12.0, 12.5);
        let back = lunch + dice.between(8, 25.0, 70.0) as i64 * MINUTE;
        runs[0].holes.push(range(lunch, back));
    }
    runs
}

/// The time since the last start of the PC. The user is there now.
fn until_now(time: TimeRange, dice: Noise) -> Run {
    let mut holes = Vec::new();
    for day in time.start.div_euclid(DAY)..=time.end.div_euclid(DAY) {
        let dice = dice.of(day as u64);
        let at = |hour: f64| day * DAY + (hour * HOUR as f64) as i64;
        let lunch = at(dice.between(0, 12.0, 12.4));
        let night = at(dice.between(1, 22.6, 23.6));
        holes.push(range(lunch, lunch + 34 * MINUTE));
        holes.push(range(night, at(dice.between(2, 31.6, 33.0))));
    }
    // The user has been back for a while.
    holes.retain(|hole| hole.start > time.start + HOUR && hole.end < time.end - 90 * MINUTE);
    // Gone for a coffee.
    let coffee = range(time.end - 46 * MINUTE, time.end - 42 * MINUTE + 20);
    if coffee.start > time.start + 10 * MINUTE {
        holes.push(coffee);
    }
    Run { time, holes }
}

/// Saturday or Sunday. The first day of 1970 was a Thursday.
pub(super) fn is_weekend(day: i64) -> bool {
    (day + 3).rem_euclid(7) >= 5
}

pub(super) fn range(start: i64, end: i64) -> TimeRange {
    TimeRange { start, end }
}

/// The seconds that both have in common.
pub(super) fn overlap(one: TimeRange, other: TimeRange) -> i64 {
    (one.end.min(other.end) - one.start.max(other.start)).max(0)
}
