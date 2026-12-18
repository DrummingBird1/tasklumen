//! Small calculations that several rules share.

use crate::model::Ratio;

/// 0 at `from`, 1 at `to`, and never outside of that. `from` can be the larger one.
pub(super) fn lin(x: f64, from: f64, to: f64) -> f64 {
    if from == to {
        return if x >= to { 1. } else { 0. };
    }
    ((x - from) / (to - from)).clamp(0., 1.)
}

/// A share for a sentence or a picture. Nothing is more than the whole there.
pub(super) fn ratio(x: f64) -> Ratio {
    Ratio::try_from(x.clamp(0., 1.) as f32).unwrap_or(Ratio::ZERO)
}

/// A limit in seconds as milliseconds.
pub(super) fn seconds(limit: u16) -> u64 {
    u64::from(limit) * 1000
}

/// The mean of a reading over time: one that stood for five seconds counts five times as much as
/// one that stood for one.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Mean {
    sum: f64,
    ms: u64,
}

impl Mean {
    pub(super) fn add(&mut self, value: f64, ms: u64) {
        self.sum += value * ms as f64;
        self.ms += ms;
    }

    /// The mean since the last call.
    pub(super) fn take(&mut self) -> Option<f64> {
        let Self { sum, ms } = std::mem::take(self);
        (ms > 0).then(|| sum / ms as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_works_in_both_directions_and_stops_at_its_ends() {
        for (x, from, to, expected) in [
            (0.925, 0.85, 1., 0.5),
            (0.055, 0.10, 0.01, 0.5),
            (0.5, 0.85, 1., 0.),
            (2., 0.85, 1., 1.),
            (0., 0.1, 0.01, 1.),
        ] {
            assert!((lin(x, from, to) - expected).abs() < 1e-12, "{x}");
        }
        // A test of the limits can put both ends on the same value.
        assert_eq!((lin(1., 2., 2.), lin(2., 2., 2.)), (0., 1.));
    }

    #[test]
    fn a_mean_counts_time_and_not_readings() {
        let mut mean = Mean::default();
        assert_eq!(mean.take(), None);
        mean.add(1., 1000);
        mean.add(0.5, 3000);
        assert_eq!(mean.take(), Some(0.625));
        assert_eq!(mean.take(), None);
    }
}
