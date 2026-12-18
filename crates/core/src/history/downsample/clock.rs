//! From the time since Windows started to the time of the calendar.

use super::readings::Span;
use crate::model::Mono;

/// The clock of the PC. It comes in whole seconds, and the user or Windows can set it at any time.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Clock {
    /// The calendar minus [`Mono`], in milliseconds.
    offset: Option<i64>,
}

impl Clock {
    /// A difference up to this is the normal work of keeping the clock right.
    const SMALL: u64 = 5000;

    /// Takes the time of a new frame. `true` if somebody set the clock since the last one.
    ///
    /// A frame can come at any moment of its second. The offset changes only as far as it must, so
    /// that one second after the other has its full length.
    pub(super) fn set(&mut self, now: Mono, unix_s: i64) -> bool {
        let begins = unix_s.saturating_mul(1000).saturating_sub(millis(now));
        let before = self.offset.unwrap_or(begins);
        let offset = before.clamp(begins, begins.saturating_add(999));
        let was_set = before.abs_diff(offset) > Self::SMALL;
        self.offset = Some(if was_set { begins } else { offset });
        was_set
    }

    /// Milliseconds since 1970, UTC. `None` before the first frame.
    pub(super) fn millis(&self, at: Mono) -> Option<i64> {
        Some(self.offset?.saturating_add(millis(at)))
    }

    pub(super) fn seconds(&self, at: Mono) -> Option<i64> {
        Some(self.millis(at)?.div_euclid(1000))
    }

    /// Cuts a time into the pieces that lie in buckets of this length.
    pub(super) fn pieces(&self, span: Span, step_s: u32) -> impl Iterator<Item = Piece> + use<> {
        let ends = self.millis(span.to).unwrap_or_default();
        let mut from = self.millis(span.from).unwrap_or(ends);
        let step = i64::from(step_s) * 1000;
        std::iter::from_fn(move || {
            if from >= ends {
                return None;
            }
            let bucket = from.div_euclid(step) * step;
            let to = ends.min(bucket.saturating_add(step));
            let piece = Piece {
                t: bucket / 1000,
                ms: (to - from) as u32,
                is_last: to == ends,
            };
            from = to;
            Some(piece)
        })
    }
}

/// The part of a time that lies in one bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    /// When the bucket begins, in seconds since 1970.
    pub(super) t: i64,
    pub(super) ms: u32,
    pub(super) is_last: bool,
}

fn millis(at: Mono) -> i64 {
    at.0.try_into().unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_follows_small_steps_and_notices_large_ones() {
        let mut clock = Clock::default();
        assert_eq!(clock.millis(Mono(0)), None);
        assert!(!clock.set(Mono(700), 1000));
        assert_eq!(clock.millis(Mono(700)), Some(1_000_000));
        // This frame came early in its second: the one before was at its end.
        assert!(!clock.set(Mono(1200), 1001));
        assert_eq!(clock.millis(Mono(1200)), Some(1_001_000));
        assert!(!clock.set(Mono(2100), 1001));
        assert_eq!(clock.millis(Mono(2100)), Some(1_001_900));
        assert!(!clock.set(Mono(3100), 1006));
        assert!(clock.set(Mono(4100), 1013));
        assert!(clock.set(Mono(5100), 900));
        assert_eq!(clock.seconds(Mono(5100)), Some(900));
    }

    #[test]
    fn a_time_is_cut_at_the_ends_of_the_buckets() {
        let mut clock = Clock::default();
        clock.set(Mono(0), 100);
        let span = |from, to| Span {
            from: Mono(from),
            to: Mono(to),
        };
        let pieces: Vec<_> = clock.pieces(span(9_600, 21_000), 10).collect();
        let piece = |t, ms, is_last| Piece { t, ms, is_last };
        assert_eq!(
            pieces,
            [
                piece(100, 400, false),
                piece(110, 10_000, false),
                piece(120, 1000, true),
            ]
        );
        assert_eq!(clock.pieces(span(5, 5), 10).count(), 0);
        // Before 1970, on a PC with an empty clock battery.
        clock.set(Mono(0), -5);
        let pieces: Vec<_> = clock.pieces(span(0, 10_000), 10).collect();
        assert_eq!(pieces, [piece(-10, 5000, false), piece(0, 5000, true)]);
    }
}
