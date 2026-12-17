//! Numbers that look like chance and come out the same each time, on every kind of processor: only
//! additions, multiplications and divisions, which are exact by definition.

/// Passes every number exactly once, so that neighbours end up far apart.
fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The same number for the same text.
pub(super) fn hash(text: &str) -> u64 {
    mix(text.bytes().fold(0xCBF2_9CE4_8422_2325, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    }))
}

/// Chance without a memory: every question has one answer, in whatever order the questions come.
#[derive(Clone, Copy, Debug)]
pub(super) struct Noise(u64);

impl Noise {
    pub(super) fn new(seed: u64) -> Self {
        Self(mix(seed))
    }

    /// A source of its own for one thing.
    pub(super) fn of(self, what: u64) -> Self {
        Self(mix(self.0 ^ mix(what)))
    }

    pub(super) fn named(self, name: &str) -> Self {
        self.of(hash(name))
    }

    pub(super) fn number(self, place: u64) -> u64 {
        mix(self.0.wrapping_add(mix(place)))
    }

    /// From 0 up to, but not including, 1.
    pub(super) fn at(self, place: u64) -> f64 {
        (self.number(place) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// From `low` to `high`.
    pub(super) fn between(self, place: u64, low: f64, high: f64) -> f64 {
        low + (high - low) * self.at(place)
    }

    /// A smooth curve from 0 to 1 that reaches a new height every `every` steps.
    pub(super) fn drift(self, at: u64, every: u64) -> f64 {
        let part = (at % every) as f64 / every as f64;
        let eased = part * part * (3.0 - 2.0 * part);
        let from = self.at(at / every);
        from + (self.at(at / every + 1) - from) * eased
    }

    /// Something that happens now and then: its strength from 0 to 1 while it lasts, else 0. Of all
    /// stretches of `every` steps, `share` have one, and it takes up to half of the stretch.
    pub(super) fn burst(self, at: u64, every: u64, share: f64) -> f64 {
        let stretch = at / every;
        let dice = self.of(stretch);
        if dice.at(0) >= share {
            return 0.0;
        }
        let long = 1 + dice.number(1) % (every / 2).max(1);
        let begins = dice.number(2) % (every - long + 1);
        let inside = (begins..begins + long).contains(&(at % every));
        if inside {
            dice.between(3, 0.4, 1.0)
        } else {
            0.0
        }
    }

    /// What [`Self::burst`] is on average.
    pub(super) fn usual_burst(every: u64, share: f64) -> f64 {
        let longest = (every / 2).max(1) as f64;
        share * (1.0 + longest) / 2.0 / every as f64 * 0.7
    }
}

/// How much a person does at a PC in every hour of the day, as a share of the busiest hour.
const DAY: [f64; 24] = [
    0.25, 0.20, 0.20, 0.20, 0.20, 0.25, 0.35, 0.55, 0.80, 0.95, 1.00, 1.00, 0.75, 0.85, 1.00, 0.95,
    0.90, 0.80, 0.65, 0.75, 0.80, 0.70, 0.50, 0.35,
];

/// The share of [`DAY`] at a moment, without a jump from one hour to the next.
pub(super) fn rhythm(unix_s: i64) -> f64 {
    let second = unix_s.rem_euclid(86_400);
    let hour = (second / 3600) as usize;
    let part = (second % 3600) as f64 / 3600.0;
    DAY[hour] + (DAY[(hour + 1) % 24] - DAY[hour]) * part
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers() {
        // Fixed numbers: pictures and recordings made with a seed must stay what they were.
        let noise = Noise::new(7).named("Harbor Sync");
        assert_eq!(
            noise.number(0),
            Noise::new(7).named("Harbor Sync").number(0)
        );
        assert_ne!(
            noise.number(0),
            Noise::new(8).named("Harbor Sync").number(0)
        );
        assert_ne!(noise.number(0), noise.number(1));
        assert_eq!(hash(""), mix(0xCBF2_9CE4_8422_2325));
    }

    #[test]
    fn chance_is_spread_evenly() {
        let noise = Noise::new(1);
        let mean = (0..10_000).map(|place| noise.at(place)).sum::<f64>() / 10_000.0;
        assert!((0.49..0.51).contains(&mean), "{mean}");
    }

    #[test]
    fn a_drift_never_jumps() {
        let noise = Noise::new(2);
        for at in 0..5_000 {
            let step = noise.drift(at + 1, 60) - noise.drift(at, 60);
            assert!(step.abs() < 0.03, "{at}: {step}");
        }
    }

    #[test]
    fn bursts_are_short_and_rare() {
        let noise = Noise::new(3);
        let busy = (0..10_000).filter(|at| noise.burst(*at, 20, 0.5) > 0.0);
        let share = busy.count() as f64 / 10_000.0;
        assert!((0.08..0.22).contains(&share), "{share}");
        let mean = (0..50_000).map(|at| noise.burst(at, 20, 0.5)).sum::<f64>() / 50_000.0;
        let usual = Noise::usual_burst(20, 0.5);
        assert!((mean / usual - 1.0).abs() < 0.1, "{mean}, {usual}");
    }

    #[test]
    fn a_day_begins_where_the_last_one_ended() {
        assert!(rhythm(3 * 3600) < rhythm(11 * 3600));
        let jump = rhythm(86_399) - rhythm(86_400);
        assert!(jump.abs() < 0.001, "{jump}");
        assert_eq!(rhythm(-86_400), rhythm(0));
    }
}
