//! One test of a rule over time: when it begins to count, and when it stops.
//!
//! Time is always seconds of measured time and never a number of samples, because the periods
//! change. A sample whose signal is missing counts for neither side.

use super::{
    Basis,
    reading::New,
    thresholds::States,
    track::{Clock, Track},
};
use crate::model::Mono;
use serde::{Deserialize, Serialize};

/// How much of which time a test has to hold.
///
/// The limit for the end is looser than the limit for the beginning. Between the two nothing
/// changes, so a value near the limit does not make the sentence come and go.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    /// The share of the window, from 0 to 1.
    pub enter_cov: f32,
    pub enter_window_s: u16,
    pub exit_cov: f32,
    pub exit_window_s: u16,
}

impl Hold {
    /// The window of the beginning in milliseconds.
    pub(super) fn enter_window(&self) -> u64 {
        u64::from(self.enter_window_s) * 1000
    }

    /// How much of that window the test has to hold. So nothing begins to count earlier than this.
    pub(super) fn enter_time(&self) -> u64 {
        part(self.enter_cov, self.enter_window())
    }

    fn exit_window(&self) -> u64 {
        u64::from(self.exit_window_s) * 1000
    }

    fn exit_time(&self) -> u64 {
        part(self.exit_cov, self.exit_window())
    }
}

/// Rounded, because a share such as 0.7 is not exact.
pub(super) fn part(share: f32, whole: u64) -> u64 {
    (f64::from(share) * whole as f64 + 0.5).floor() as u64
}

/// What a sample says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Test {
    Enter,
    Exit,
    /// It is between the two limits.
    Between,
}

impl Test {
    pub(super) fn of(enter: bool, exit: bool) -> Self {
        if enter {
            Self::Enter
        } else if exit {
            Self::Exit
        } else {
            Self::Between
        }
    }
}

/// What a frame brings for one condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sample {
    /// Nothing new was read. The next sample counts for this time too.
    Nothing,
    /// A reading that the test needs is not there.
    Missing,
    /// Such as the load of the processor: it describes all the time since the sample before it.
    Rate(Test),
    /// Such as free memory: it describes only this moment. The time between two of them counts if
    /// both say the same.
    Level(Test),
}

impl Sample {
    pub(super) fn rate(new: New, test: Option<Test>) -> Self {
        Self::of(new, test, Self::Rate)
    }

    pub(super) fn level(new: New, test: Option<Test>) -> Self {
        Self::of(new, test, Self::Level)
    }

    fn of(new: New, test: Option<Test>, kind: fn(Test) -> Self) -> Self {
        match test {
            None => Self::Missing,
            Some(_) if new.is_none() => Self::Nothing,
            Some(test) => kind(test),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// No sample in the window met the enter test.
    Idle,
    /// At least one did, but not for long enough.
    Pending,
    /// It counts, also while samples already meet the exit test.
    Active,
}

/// A test with its memory.
#[derive(Clone, Debug)]
pub(super) struct Condition {
    phase: Phase,
    /// `None` is time in which a reading was missing.
    track: Track<Option<Test>>,
    /// Up to here the time is in the track.
    last: Mono,
    /// What the last sample said.
    said: Option<Test>,
    entered: Option<Mono>,
    last_enter: Option<Mono>,
    /// When the present stretch began, and how much of it was measured, in milliseconds.
    begun: Mono,
    measured: u64,
    /// All samples so far met the enter test, and there were this many of them.
    always: Option<u32>,
    early: bool,
    /// When it began to count, as an early result or as a certain one.
    counted: Option<Mono>,
    /// Since when the means of the last seconds have not met the enter test, and since when they
    /// have met the exit test.
    weak: Option<Mono>,
    leaves: Option<Mono>,
}

impl Condition {
    /// If more than this part of the window is missing, nobody can say anything.
    const MOST_MISSING: f32 = 0.30;

    /// A result is early only with two samples and after this time, in milliseconds.
    pub(super) const FIRST_EARLY: u64 = 3000;

    /// For this long after it began to count, a rule may still ask for faster readings.
    const WANTS_MORE_MS: u64 = 60_000;

    /// `from`: the time from which on its first sample counts.
    pub(super) fn new(from: Mono) -> Self {
        Self {
            phase: Phase::Idle,
            track: Track::default(),
            last: from,
            said: None,
            entered: None,
            last_enter: None,
            begun: from,
            measured: 0,
            always: Some(0),
            early: false,
            counted: None,
            weak: None,
            leaves: None,
        }
    }

    /// The same for something that is only worth a sentence when it is certain.
    pub(super) fn patient(from: Mono) -> Self {
        Self {
            always: None,
            ..Self::new(from)
        }
    }

    pub(super) fn observe(&mut self, clock: Clock, hold: &Hold, sample: Sample) {
        let said = match sample {
            Sample::Nothing => return,
            Sample::Missing => None,
            Sample::Rate(test) | Sample::Level(test) => Some(test),
        };
        let counts = match sample {
            Sample::Level(_) if self.said != said => Some(Test::Between),
            _ => said,
        };
        let now = clock.now;
        let keep = hold.enter_window().max(hold.exit_window());
        self.track.push(self.last, now, counts, keep);
        if said.is_some() {
            self.measured += clock.since(self.last);
            self.always = match self.always {
                Some(count) if said == Some(Test::Enter) => Some(count + 1),
                _ => None,
            };
        }
        if said == Some(Test::Enter) {
            self.last_enter = Some(now);
        }
        self.said = said;
        self.last = now;
        self.decide(clock, hold);
    }

    fn decide(&mut self, clock: Clock, hold: &Hold) {
        let now = clock.now;
        let active = self.phase == Phase::Active;
        let window = if active {
            hold.exit_window()
        } else {
            hold.enter_window()
        };
        // At the start the window is only as long as the time since then.
        let missing = self.track.time(None, now, window);
        let blind = missing > part(Self::MOST_MISSING, window.min(clock.age()));
        let ends = || self.track.time(Some(Test::Exit), now, window) >= hold.exit_time();
        let begins = || self.track.time(Some(Test::Enter), now, window) >= hold.enter_time();
        self.phase = if blind || (active && ends()) {
            Phase::Idle
        } else if active || begins() {
            Phase::Active
        } else if self.last_enter.is_some_and(|at| clock.since(at) <= window) {
            Phase::Pending
        } else {
            Phase::Idle
        };
        if !active && self.phase == Phase::Active {
            let begun = self.track.first(Some(Test::Enter), now, window);
            self.begun = begun.unwrap_or(now);
            let length = clock.since(self.begun);
            self.measured = length - self.track.time(None, now, length);
            self.entered = Some(now);
        }
        self.early = self.phase == Phase::Pending
            && self.always.is_some_and(|count| count >= 2)
            && (Self::FIRST_EARLY..hold.enter_time()).contains(&clock.age());
    }

    /// Follows `observe` in every frame. `means` is the same test on the means of the last seconds,
    /// where one sample alone changes nothing. `None`: there are none, and nothing changes.
    ///
    /// A value that swings can meet the exit test as a mean all the time and still never end the
    /// condition. After a while it ends here.
    pub(super) fn settle(&mut self, clock: Clock, limits: &States, means: Option<Test>) {
        if !self.counts() || self.counted.is_none() {
            self.counted = self.counts().then_some(clock.now);
            self.weak = None;
            self.leaves = None;
        }
        if let Some(means) = means {
            let since =
                |before: Option<Mono>, holds: bool| holds.then(|| before.unwrap_or(clock.now));
            self.weak = since(self.weak, means != Test::Enter);
            self.leaves = since(self.leaves, means == Test::Exit);
        }
        let longest = (u64::from(limits.ended_s) + u64::from(limits.over_s)) * 1000;
        if self.is_active() && self.easing(clock).is_some_and(|time| time >= longest) {
            self.stop(clock.now);
        }
    }

    /// Ends it at once, because what it is about is over. The time up to now counts for nothing.
    pub(super) fn stop(&mut self, now: Mono) {
        self.phase = Phase::Idle;
        self.track.clear();
        self.last = now;
        self.said = None;
        self.last_enter = None;
        self.always = None;
        self.early = false;
        self.counted = None;
        self.weak = None;
        self.leaves = None;
    }

    pub(super) fn is_active(&self) -> bool {
        self.phase == Phase::Active
    }

    /// For the whole window nothing pointed to it.
    pub(super) fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    /// It may stand in a sentence. If it is not active, then it has been like this in every sample
    /// since the start, but not for long enough to be certain.
    pub(super) fn counts(&self) -> bool {
        self.is_active() || self.early
    }

    /// It began to count in this frame.
    pub(super) fn begins(&self, clock: Clock) -> bool {
        self.counted == Some(clock.now)
    }

    /// For how many milliseconds the means have not met the enter test. `None`: they do.
    pub(super) fn weak(&self, clock: Clock) -> Option<u64> {
        self.weak.map(|since| clock.since(since))
    }

    /// For how many milliseconds the means have met the exit test. `None`: they do not.
    pub(super) fn easing(&self, clock: Clock) -> Option<u64> {
        self.leaves.map(|since| clock.since(since))
    }

    /// Faster readings would help to decide, or to name an app.
    pub(super) fn wants_more(&self, clock: Clock) -> bool {
        match self.phase {
            Phase::Idle => false,
            Phase::Pending => true,
            Phase::Active => {
                let entered = self.entered.unwrap_or(clock.now);
                clock.since(entered) <= Self::WANTS_MORE_MS
            }
        }
    }

    /// When the present stretch began.
    pub(super) fn begun(&self) -> Mono {
        self.begun
    }

    /// For how many whole seconds of the present stretch something was measured.
    pub(super) fn seconds(&self) -> u32 {
        (self.measured / 1000).try_into().unwrap_or(u32::MAX)
    }

    pub(super) fn basis(&self, clock: Clock, hold: &Hold) -> Basis {
        if !self.early {
            return Basis::Measured {
                s: self.seconds(),
                of: None,
            };
        }
        // The last sample before the end of this time can be a while ago.
        let needed = hold.enter_time().div_ceil(1000);
        let count = |seconds: u64| seconds.try_into().unwrap_or(u32::MAX);
        Basis::Measured {
            s: count(needed.min(clock.age() / 1000)),
            of: Some(count(needed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::track::Minute;

    const HOLD: Hold = Hold {
        enter_cov: 0.75,
        enter_window_s: 20,
        exit_cov: 0.80,
        exit_window_s: 15,
    };

    /// Feeds one sample a second.
    struct Run {
        condition: Condition,
        clock: Clock,
    }

    impl Run {
        fn new() -> Self {
            let start = Mono(50_000);
            Self {
                condition: Condition::new(start),
                clock: Clock {
                    start,
                    before: start,
                    now: start,
                },
            }
        }

        fn step(&mut self, seconds: u64, sample: Sample) -> &mut Self {
            self.clock.before = self.clock.now;
            self.clock.now.0 += seconds * 1000;
            self.condition.observe(self.clock, &HOLD, sample);
            self
        }

        fn many(&mut self, count: usize, sample: Sample) -> &mut Self {
            for _ in 0..count {
                self.step(1, sample);
            }
            self
        }

        fn is_early(&self) -> bool {
            self.condition.counts() && !self.condition.is_active()
        }

        fn basis(&self) -> (u32, Option<u32>) {
            match self.condition.basis(self.clock, &HOLD) {
                Basis::Measured { s, of } => (s, of),
                Basis::Reported => unreachable!(),
            }
        }
    }

    /// The same with the load of a processor. It begins at 85 % and ends at 70 %.
    struct Load {
        run: Run,
        minute: Minute,
    }

    impl Load {
        fn new() -> Self {
            Self {
                run: Run::new(),
                minute: Minute::default(),
            }
        }

        /// One more second. For how long the means have been below the limit for the end.
        fn second(&mut self, load: f64) -> Option<u64> {
            let test = |load: f64| Test::of(load >= 0.85, load < 0.70);
            self.run.step(1, Sample::Rate(test(load)));
            let clock = self.run.clock;
            self.minute.add(clock.now, Some(clock.before), Some(load));
            let mean = self.minute.mean(clock.now, 5000).map(test);
            let condition = &mut self.run.condition;
            condition.settle(clock, &States::default(), mean);
            condition.easing(clock).filter(|_| condition.is_active())
        }
    }

    #[test]
    fn it_begins_and_ends_after_its_time() {
        let mut run = Run::new();
        run.many(2, Sample::Rate(Test::Enter));
        assert!(!run.condition.counts() && run.condition.wants_more(run.clock));
        run.step(1, Sample::Rate(Test::Enter));
        assert!(run.is_early());
        assert_eq!(run.basis(), (3, Some(15)));
        run.many(11, Sample::Rate(Test::Enter));
        assert!(run.is_early());
        run.step(1, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
        assert_eq!(run.basis(), (15, None));
        // Between the limits nothing changes, however long it lasts.
        run.many(100, Sample::Rate(Test::Between));
        assert!(run.condition.is_active());
        assert_eq!(run.basis(), (115, None));
        run.many(11, Sample::Rate(Test::Exit));
        assert!(run.condition.is_active());
        run.step(1, Sample::Rate(Test::Exit));
        assert!(!run.condition.counts() && !run.condition.wants_more(run.clock));
    }

    #[test]
    fn an_early_result_lasts_until_the_next_sample_decides() {
        for (last, active) in [(Test::Enter, true), (Test::Between, false)] {
            let mut run = Run::new();
            run.step(1, Sample::Rate(Test::Enter));
            for _ in 0..2 {
                run.step(6, Sample::Rate(Test::Enter));
            }
            run.many(5, Sample::Nothing);
            // It never says that more was measured than is needed.
            assert!(run.is_early());
            assert_eq!(run.basis(), (15, Some(15)));
            run.step(1, Sample::Rate(last));
            assert!(!run.is_early());
            assert_eq!(run.condition.is_active(), active);
        }
    }

    #[test]
    fn the_means_say_when_it_is_almost_over() {
        let mut load = Load::new();
        let mut eased = Vec::new();
        for second in 1..=52 {
            let busy = if second <= 40 { 0.94 } else { 0.05 };
            if load.second(busy).is_some() {
                eased.push(second);
            }
        }
        // 94, 94, 94, 5 and 5 are 58 as a mean. After 12 seconds it is over anyway.
        assert_eq!(eased, (42..52).collect::<Vec<_>>());
        assert!(!load.run.condition.counts());
    }

    #[test]
    fn a_load_that_swings_does_not_count_for_ever() {
        let mut load = Load::new();
        for _ in 0..20 {
            load.second(0.90);
        }
        let mut seconds = 0;
        while load.run.condition.counts() {
            let swing = if seconds % 3 == 0 { 0.75 } else { 0.10 };
            load.second(swing);
            seconds += 1;
        }
        assert!((65..75).contains(&seconds), "{seconds}");
        // Then it has to last for its whole time again.
        for _ in 0..14 {
            load.second(0.90);
        }
        assert!(!load.run.condition.counts());
        load.second(0.90);
        assert!(load.run.condition.is_active());
    }

    #[test]
    fn the_time_counts_and_not_the_number_of_samples() {
        let mut run = Run::new();
        run.step(5, Sample::Rate(Test::Enter));
        run.step(4, Sample::Nothing).step(1, Sample::Nothing);
        run.step(4, Sample::Rate(Test::Enter));
        assert!(!run.condition.is_active());
        run.step(1, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
    }

    #[test]
    fn a_level_counts_only_between_two_samples_that_agree() {
        let mut run = Run::new();
        run.step(30, Sample::Level(Test::Enter));
        run.step(14, Sample::Level(Test::Enter));
        assert!(!run.condition.is_active());
        run.step(10, Sample::Level(Test::Exit));
        run.step(10, Sample::Level(Test::Enter));
        assert!(!run.condition.is_active());
        run.step(15, Sample::Level(Test::Enter));
        assert!(run.condition.is_active());
    }

    #[test]
    fn one_other_sample_at_the_start_ends_an_early_result_for_good() {
        let mut run = Run::new();
        run.many(6, Sample::Rate(Test::Enter));
        run.step(1, Sample::Rate(Test::Between));
        run.step(1, Sample::Rate(Test::Enter));
        assert!(!run.condition.counts() && run.condition.wants_more(run.clock));
    }

    #[test]
    fn missing_readings_support_neither_side() {
        let mut run = Run::new();
        run.many(16, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
        // 4 of 15 seconds are less than 30 %, 5 are more.
        run.many(4, Sample::Missing);
        assert!(run.condition.is_active());
        assert_eq!(run.condition.seconds(), 16);
        run.step(1, Sample::Missing);
        assert!(!run.condition.counts());
        // 7 of 20 seconds are more than 30 % too, so it does not begin again before they have left
        // the window for the most part.
        run.many(2, Sample::Missing);
        run.many(13, Sample::Rate(Test::Enter));
        assert!(!run.condition.is_active());
        run.many(2, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
    }

    #[test]
    fn single_peaks_never_add_up_to_a_long_measurement() {
        let mut run = Run::new();
        for _ in 0..50 {
            run.step(1, Sample::Rate(Test::Enter));
            run.many(9, Sample::Rate(Test::Exit));
        }
        assert!(run.condition.wants_more(run.clock) && !run.condition.counts());
        run.many(15, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
        assert!(run.condition.seconds() <= 20);
    }

    #[test]
    fn time_before_a_stop_is_never_counted_later() {
        let mut run = Run::new();
        run.step(1, Sample::Rate(Test::Exit));
        for _ in 0..100 {
            run.clock.now.0 += 1000;
            run.condition.stop(run.clock.now);
        }
        run.step(1, Sample::Rate(Test::Enter));
        assert!(!run.condition.counts());
        run.many(14, Sample::Rate(Test::Enter));
        assert!(run.condition.is_active());
        assert_eq!(run.condition.seconds(), 15);
    }
}
