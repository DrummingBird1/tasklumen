//! What was the case in the last seconds or minutes.

use crate::model::Mono;
use std::collections::VecDeque;

/// The time of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Clock {
    /// When the measuring began: at the first frame, or when the PC woke up.
    pub(super) start: Mono,
    /// The frame before this one. At the start it is the same moment.
    pub(super) before: Mono,
    pub(super) now: Mono,
}

impl Clock {
    /// Milliseconds since the measuring began.
    pub(super) fn age(self) -> u64 {
        self.now.0.saturating_sub(self.start.0)
    }

    /// The time that this frame describes.
    pub(super) fn step(self) -> u64 {
        self.now.0.saturating_sub(self.before.0)
    }

    pub(super) fn since(self, earlier: Mono) -> u64 {
        self.now.0.saturating_sub(earlier.0)
    }
}

/// Stretches of time without gaps between them, and what was the case in each.
#[derive(Clone, Debug)]
pub(super) struct Track<K> {
    stretches: VecDeque<Stretch<K>>,
}

#[derive(Clone, Copy, Debug)]
struct Stretch<K> {
    from: Mono,
    to: Mono,
    what: K,
}

impl<K> Default for Track<K> {
    fn default() -> Self {
        Self {
            stretches: VecDeque::new(),
        }
    }
}

impl<K: Copy + PartialEq> Track<K> {
    /// Adds the newest stretch. What is older than `keep` milliseconds is forgotten.
    pub(super) fn push(&mut self, from: Mono, to: Mono, what: K, keep: u64) {
        if to <= from {
            return;
        }
        match self.stretches.back_mut() {
            Some(last) if last.what == what && last.to == from => last.to = to,
            _ => self.stretches.push_back(Stretch { from, to, what }),
        }
        let oldest = to.0.saturating_sub(keep);
        while self.stretches.front().is_some_and(|it| it.to.0 <= oldest) {
            self.stretches.pop_front();
        }
    }

    /// For how many of the last `window` milliseconds it was like this.
    pub(super) fn time(&self, what: K, now: Mono, window: u64) -> u64 {
        let start = now.0.saturating_sub(window);
        self.stretches
            .iter()
            .filter(|it| it.what == what)
            .map(|it| it.to.0.min(now.0).saturating_sub(it.from.0.max(start)))
            .sum()
    }

    /// When it was like this for the first time in the last `window` milliseconds.
    pub(super) fn first(&self, what: K, now: Mono, window: u64) -> Option<Mono> {
        let start = Mono(now.0.saturating_sub(window));
        let mut those = self.stretches.iter().filter(|it| it.what == what);
        those.find(|it| it.to > start).map(|it| it.from.max(start))
    }

    pub(super) fn clear(&mut self) {
        self.stretches.clear();
    }
}

/// One reading over the last minute.
#[derive(Clone, Debug, Default)]
pub(super) struct Minute {
    /// Each one stands for the time from the one before it up to its own.
    readings: VecDeque<Stretch<f64>>,
    /// The newest one failed.
    failed: bool,
}

impl Minute {
    const SECONDS: u64 = 60;

    /// Nothing happens if it was not read again, or if there is no value. Then there is a gap.
    pub(super) fn add(&mut self, now: Mono, new: Option<Mono>, value: Option<f64>) {
        let Some(from) = new else {
            return;
        };
        self.failed = value.is_none();
        if let Some(value) = value {
            self.push(from, now, value);
        }
    }

    fn push(&mut self, from: Mono, to: Mono, value: f64) {
        if to <= from {
            return;
        }
        self.readings.push_back(Stretch {
            from,
            to,
            what: value,
        });
        let oldest = to.0.saturating_sub(Self::SECONDS * 1000);
        while self.readings.front().is_some_and(|it| it.to.0 <= oldest) {
            self.readings.pop_front();
        }
    }

    /// The mean of the last `window` milliseconds. `None` without any reading in them.
    pub(super) fn mean(&self, now: Mono, window: u64) -> Option<f64> {
        let start = now.0.saturating_sub(window);
        let mut mean = super::math::Mean::default();
        for it in &self.readings {
            let ms = it.to.0.min(now.0).saturating_sub(it.from.0.max(start));
            mean.add(it.what, ms);
        }
        mean.take()
    }

    /// The same for a number that is shown. A reading that comes less often counts until the next
    /// one.
    pub(super) fn recent(&self, now: Mono, window: u64) -> Option<f64> {
        let last = || self.last().filter(|_| !self.failed);
        self.mean(now, window).or_else(last)
    }

    pub(super) fn last(&self) -> Option<f64> {
        self.readings.back().map(|it| it.what)
    }

    /// One value for each of the last 60 seconds, the oldest one first. A second without a reading
    /// has none.
    pub(super) fn seconds(&self, now: Mono) -> Vec<Option<f32>> {
        let mut readings = self.readings.iter().peekable();
        (0..Self::SECONDS)
            .rev()
            .map(|ago| {
                // The middle of the second, so that a reading that comes a little late still
                // belongs to its own.
                let moment = (now.0 * 2).checked_sub(ago * 2000 + 1000)?;
                while readings.next_if(|it| it.to.0 * 2 <= moment).is_some() {}
                let reading = readings.peek()?;
                (reading.from.0 * 2 <= moment).then_some(reading.what as f32)
            })
            .collect()
    }

    pub(super) fn clear(&mut self) {
        self.readings.clear();
        self.failed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_counts_only_the_window() {
        let mut track = Track::default();
        track.push(Mono(0), Mono(4000), 'a', 10_000);
        track.push(Mono(4000), Mono(5000), 'b', 10_000);
        track.push(Mono(5000), Mono(9000), 'a', 10_000);
        assert_eq!(track.time('a', Mono(9000), 60_000), 8000);
        assert_eq!(track.time('a', Mono(9000), 6000), 5000);
        assert_eq!(track.time('b', Mono(9000), 4000), 0);
        assert_eq!(track.first('a', Mono(9000), 6000), Some(Mono(3000)));
        assert_eq!(track.first('a', Mono(9000), 4500), Some(Mono(5000)));
        // The first second is older than ten seconds by now.
        track.push(Mono(9000), Mono(15_000), 'b', 10_000);
        assert_eq!(track.time('a', Mono(15_000), 60_000), 4000);
    }

    #[test]
    fn a_second_without_a_reading_is_a_gap_and_not_a_zero() {
        let mut minute = Minute::default();
        minute.push(Mono(100_000), Mono(105_000), 0.25);
        minute.push(Mono(107_000), Mono(108_100), 0.75);
        let values = minute.seconds(Mono(108_000));
        assert_eq!(values.len(), 60);
        assert_eq!(values[51], None);
        assert_eq!(values[52..57], [Some(0.25); 5]);
        assert_eq!(values[57..], [None, None, Some(0.75)]);
        assert_eq!(minute.mean(Mono(108_000), 2000), Some(0.75));
        assert_eq!(minute.mean(Mono(108_000), 500_000), Some(2. / 6.));
        assert_eq!(minute.mean(Mono(200_000), 2000), None);
        // Right after the start of Windows there is no minute before now.
        assert_eq!(Minute::default().seconds(Mono(1500)), vec![None; 60]);
    }

    #[test]
    fn a_reading_that_comes_seldom_counts_until_the_next_one() {
        let mut minute = Minute::default();
        minute.add(Mono(10_000), Some(Mono(0)), Some(0.5));
        assert_eq!(minute.mean(Mono(18_000), 5000), None);
        assert_eq!(minute.recent(Mono(18_000), 5000), Some(0.5));
        minute.add(Mono(20_000), Some(Mono(10_000)), None);
        assert_eq!(minute.recent(Mono(20_000), 5000), None);
    }
}
