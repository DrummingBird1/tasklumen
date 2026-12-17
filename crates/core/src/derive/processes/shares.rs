//! How the work of the processors is divided among the processes.

use super::super::{NOT_YET, counters::in_ticks};
use crate::model::{Ratio, Sig};
use std::time::Duration;

/// Windows counts processor time in steps of about 16 ms. Over this long, that is exact enough.
/// A timer that should come every second can be a little early.
const BY_TIME: Duration = Duration::from_millis(900);

/// The second list comes 150 ms after the first one. Over a shorter time nothing can be said.
const BY_CYCLES: Duration = Duration::from_millis(135);

/// What one process used between two lists. `None`: the counter went backwards.
#[derive(Clone, Copy, Debug)]
pub(super) struct Used {
    /// In the unit of [`crate::model::Ticks`].
    pub(super) time: Option<u64>,
    pub(super) cycles: Option<u64>,
}

/// The share of all processors that each process had.
///
/// `used` is `None` for a process that cannot be compared with anything. `busy` is the share of
/// this time in which the processors worked at all: they count that themselves, so the processes
/// together cannot have had more.
pub(super) fn shares(
    used: &[Option<Used>],
    wall: Duration,
    processors: Sig<usize>,
    busy: Sig<Ratio>,
) -> Vec<Sig<Ratio>> {
    if wall >= BY_TIME {
        by_time(used, wall, processors, busy)
    } else if wall >= BY_CYCLES {
        by_cycles(used, busy)
    } else {
        vec![Sig::Unavailable(NOT_YET); used.len()]
    }
}

fn by_time(
    used: &[Option<Used>],
    wall: Duration,
    processors: Sig<usize>,
    busy: Sig<Ratio>,
) -> Vec<Sig<Ratio>> {
    let whole = processors.map(|count| in_ticks(wall) * count as f64);
    let mut shares: Vec<Sig<Ratio>> = used
        .iter()
        .map(|used| {
            let time = Sig::from_option(used.and_then(|used| used.time), NOT_YET);
            time.and_then(|time| whole.and_then(|whole| Ratio::of(time as f64, whole)))
        })
        .collect();
    let sum: f64 = shares
        .iter()
        .filter_map(Sig::value)
        .map(|share| f64::from(share.get()))
        .sum();
    let most = f64::from(busy.into_value().unwrap_or(Ratio::FULL).get());
    if sum > most {
        for share in &mut shares {
            *share = share.and_then(|share| Ratio::of(f64::from(share.get()) * most, sum));
        }
    }
    shares
}

/// Cycles are exact also over a short time, but nobody knows how many there could have been. So
/// they only divide what the processors did.
fn by_cycles(used: &[Option<Used>], busy: Sig<Ratio>) -> Vec<Sig<Ratio>> {
    let cycles = |used: &Option<Used>| used.and_then(|used| used.cycles);
    let all: f64 = used
        .iter()
        .filter_map(cycles)
        .map(|cycles| cycles as f64)
        .sum();
    used.iter()
        .map(|used| {
            let cycles = Sig::from_option(cycles(used), NOT_YET);
            cycles.and_then(|cycles| {
                busy.and_then(|busy| Ratio::of(cycles as f64 * f64::from(busy.get()), all))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Why;

    const SECOND: Duration = Duration::from_secs(1);
    const TICKS: u64 = 10_000_000;

    fn used(time: u64, cycles: u64) -> Option<Used> {
        Some(Used {
            time: Some(time),
            cycles: Some(cycles),
        })
    }

    fn share(part: f64) -> Sig<Ratio> {
        Ratio::of(part, 1.)
    }

    /// Percent with three digits.
    fn percent<const N: usize>(shares: &[Sig<Ratio>]) -> [Sig<f32>; N] {
        let percent =
            |share: &Sig<Ratio>| share.map(|share| (share.percent() * 1000.).round() / 1000.);
        std::array::from_fn(|place| percent(&shares[place]))
    }

    #[test]
    fn time_is_shared_out_over_all_processors() {
        let four = Sig::Value(4);
        let load = [used(TICKS, 0), used(2 * TICKS, 0), None];
        let shares = shares(&load, SECOND, four, share(0.8));
        assert_eq!(shares, [share(0.25), share(0.5), Sig::Unavailable(NOT_YET)]);
    }

    #[test]
    fn processes_never_have_more_than_the_processors_did() {
        // Both counters say 3 s of work in a second on two processors that were busy for 90 %.
        let load = [used(2 * TICKS, 0), used(TICKS, 0)];
        let shares = shares(&load, SECOND, Sig::Value(2), share(0.9));
        assert_eq!(percent(&shares), [Sig::Value(60.), Sig::Value(30.)]);
        // Nobody knows how busy they were, but there are only two.
        let shares = super::shares(&load, SECOND, Sig::Value(2), Sig::Unavailable(NOT_YET));
        let sum: f32 = shares
            .iter()
            .filter_map(Sig::value)
            .map(|it| it.get())
            .sum();
        assert!((sum - 1.).abs() < 1e-6, "{sum}");
    }

    #[test]
    fn one_impossible_counter_does_not_push_the_others_down() {
        let load = [used(90 * TICKS, 0), used(TICKS / 2, 0)];
        let shares = shares(&load, SECOND, Sig::Value(1), share(0.5));
        assert_eq!(shares, [Sig::Unavailable(Why::SourceFailed), share(0.5)]);
    }

    #[test]
    fn over_a_short_time_the_cycles_decide() {
        // The clock of the processor time has not moved yet.
        let load = [used(0, 300), used(0, 100), None];
        let short = Duration::from_millis(150);
        let shares = shares(&load, short, Sig::Value(8), share(0.4));
        let expected = [Sig::Value(30.), Sig::Value(10.), Sig::Unavailable(NOT_YET)];
        assert_eq!(percent(&shares), expected);
        let unknown = Sig::Unavailable(Why::AccessDenied);
        let shares = super::shares(&load, short, Sig::Value(8), unknown);
        assert_eq!(shares[0], unknown);
        let shares = super::shares(&load, short / 2, Sig::Value(8), share(0.4));
        assert_eq!(shares[0], Sig::Unavailable(NOT_YET));
    }
}
