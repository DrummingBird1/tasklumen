//! From two readings of a counter to a rate, also when the counter started again at 0. And from
//! several values to one, when some of them are missing.

use super::NOT_YET;
use crate::model::{DeciC, Mono, Ratio, Sig, Why};
use std::time::Duration;

/// The last good reading of a counter. The next one is compared with it.
#[derive(Debug)]
pub(super) struct Before<T>(Option<(Mono, T)>);

impl<T> Default for Before<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Before<T> {
    /// Remembers this reading and gives back the one before, with the time between the two.
    pub(super) fn replace(&mut self, at: Mono, reading: T) -> Option<(T, Duration)> {
        let (before_at, before) = self.0.replace((at, reading))?;
        Some((before, at.since(before_at)))
    }

    pub(super) fn get(&self) -> Option<&T> {
        self.0.as_ref().map(|(_, reading)| reading)
    }

    /// The next reading is the first one again.
    pub(super) fn forget(&mut self) {
        self.0 = None;
    }
}

/// How much counters that belong together grew in a second.
///
/// If one of them is lower than before, the device or its driver started again, or the counter went
/// over its highest value. The others are then just as useless.
pub(super) fn rates<const N: usize>(
    now: [u64; N],
    before: [u64; N],
    wall: Duration,
) -> Sig<[f32; N]> {
    let seconds = wall.as_secs_f64();
    let mut rates = [0.; N];
    for ((rate, now), before) in rates.iter_mut().zip(now).zip(before) {
        match now.checked_sub(before) {
            Some(grown) if seconds > 0. => *rate = (grown as f64 / seconds) as f32,
            _ => return Sig::Unavailable(NOT_YET),
        }
    }
    Sig::Value(rates)
}

pub(super) fn rate(now: u32, before: u32, wall: Duration) -> Sig<f32> {
    rates([now.into()], [before.into()], wall).map(|[rate]| rate)
}

/// What is left of `part` without `taken`, as a share of the whole.
///
/// Windows does not read the counters of one processor or disk at exactly the same moment. So
/// `taken` can be a little more than `part`, and then nothing is left.
pub(super) fn share_left(part: u64, taken: u64, whole: u64) -> Sig<Ratio> {
    const ROUNDING: u64 = 50;
    if taken > part && taken - part <= whole / ROUNDING {
        return Ratio::of(0., whole as f64);
    }
    Ratio::of(part as f64 - taken as f64, whole as f64)
}

/// Makes one value out of several. A missing one is left out. If all are missing, the reason that
/// tells the user most stays.
pub(super) fn combine<T>(
    values: impl IntoIterator<Item = Sig<T>>,
    if_empty: Why,
    join: impl Fn(T, T) -> T,
) -> Sig<T> {
    values
        .into_iter()
        .reduce(|one, other| match (one, other) {
            (Sig::Value(one), Sig::Value(other)) => Sig::Value(join(one, other)),
            (Sig::Value(value), _) | (_, Sig::Value(value)) => Sig::Value(value),
            (Sig::Unavailable(one), Sig::Unavailable(other)) => {
                Sig::Unavailable(one.more_useful(other))
            }
        })
        .unwrap_or(Sig::Unavailable(if_empty))
}

pub(super) fn highest(shares: impl IntoIterator<Item = Sig<Ratio>>, if_empty: Why) -> Sig<Ratio> {
    combine(
        shares,
        if_empty,
        |one, other| if other > one { other } else { one },
    )
}

pub(super) fn lowest(shares: impl IntoIterator<Item = Sig<Ratio>>, if_empty: Why) -> Sig<Ratio> {
    combine(
        shares,
        if_empty,
        |one, other| if other < one { other } else { one },
    )
}

/// Tenths of a degree Celsius, if such a temperature can be real inside a PC.
pub(super) fn temperature(tenths: i64) -> Sig<DeciC> {
    match i16::try_from(tenths) {
        Ok(tenths @ -400..=1250) => Sig::Value(DeciC(tenths)),
        _ => Sig::Unavailable(Why::SourceFailed),
    }
}

/// A length of time in the unit of [`crate::model::Ticks`].
pub(super) fn in_ticks(wall: Duration) -> f64 {
    wall.as_secs_f64() * 1e7
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const MISSING: Sig<f32> = Sig::Unavailable(NOT_YET);

    #[test]
    fn a_counter_that_started_again_gives_no_rate() {
        assert_eq!(rate(300, 100, SECOND * 2), Sig::Value(100.));
        assert_eq!(rate(5, u32::MAX, SECOND), MISSING);
        assert_eq!(rate(300, 100, Duration::ZERO), MISSING);
        assert_eq!(rates([300, 5], [100, 6], SECOND), Sig::Unavailable(NOT_YET));
    }

    #[test]
    fn the_largest_rate_is_still_a_number() {
        let rate = rates([u64::MAX], [0], Duration::from_millis(1));
        assert!(rate.into_value().unwrap()[0].is_finite());
    }

    #[test]
    fn a_little_too_much_is_rounding_and_a_lot_is_a_broken_counter() {
        assert_eq!(
            share_left(1000, 250, 1000).map(Ratio::percent),
            Sig::Value(75.)
        );
        assert_eq!(share_left(1000, 1010, 1000), Sig::Value(Ratio::ZERO));
        assert_eq!(
            share_left(1000, 1100, 1000),
            Sig::Unavailable(Why::SourceFailed)
        );
        assert_eq!(share_left(0, 0, 0), Sig::Unavailable(NOT_YET));
    }

    #[test]
    fn one_engine_that_answers_is_enough_for_the_highest_load() {
        let failed = Sig::Unavailable(Why::SourceFailed);
        let first = Sig::Unavailable(NOT_YET);
        let half = Ratio::of(1., 2.);
        let none = Sig::Value(Ratio::ZERO);
        assert_eq!(highest([failed, half, none], Why::Paused), half);
        assert_eq!(lowest([failed, half, none], Why::Paused), none);
        assert_eq!(highest([first, failed], Why::Paused), failed);
        assert_eq!(
            highest([], Why::NotSupported).why(),
            Some(Why::NotSupported)
        );
    }

    #[test]
    fn only_a_temperature_that_can_be_real_is_shown() {
        assert_eq!(temperature(453), Sig::Value(DeciC(453)));
        assert_eq!(temperature(-400), Sig::Value(DeciC(-400)));
        for wrong in [-2732, 1251, 65_535, i64::MAX] {
            assert_eq!(temperature(wrong).why(), Some(Why::SourceFailed), "{wrong}");
        }
    }
}
