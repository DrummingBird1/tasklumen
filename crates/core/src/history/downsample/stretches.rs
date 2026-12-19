//! When something was recorded, and why there is nothing in between.

use crate::{
    history::TimeRange,
    model::{Mono, SignalId},
};
use std::{collections::BTreeMap, time::Duration};

/// A time without an interruption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stretch {
    /// Seconds since 1970, UTC. `end` is the first second after it.
    pub start: i64,
    pub end: i64,
    pub began: Began,
    /// The last start of Windows before it.
    pub windows_started: Option<i64>,
    /// The user ended the program after it. Otherwise Windows did, or the PC lost its power.
    pub quit: bool,
    /// What could not be read, sorted.
    pub missing: Vec<SignalId>,
}

/// What was before a [`Stretch`]. The numbers are those in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Began {
    /// The program did not run.
    Start = 0,
    /// The PC slept.
    Woke = 1,
    /// The user had paused the history.
    Resumed = 2,
    /// Somebody set the clock.
    ClockSet = 3,
}

impl Began {
    pub fn from_number(number: i64) -> Option<Self> {
        [Self::Start, Self::Woke, Self::Resumed, Self::ClockSet]
            .into_iter()
            .find(|began| *began as i64 == number)
    }
}

/// A time in which nothing was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub range: TimeRange,
    pub why: GapKind,
}

/// A reading that failed is no gap: then the time was recorded, and only that value is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapKind {
    PcOff,
    Asleep,
    /// The program did not run, also because the user had closed it.
    NotRunning,
    /// The user had paused the history.
    Paused,
    /// Somebody set the clock forward. This time never passed.
    ClockSet,
}

impl GapKind {
    /// Its name on the command line and in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Self::PcOff => "pc-off",
            Self::Asleep => "asleep",
            Self::NotRunning => "not-running",
            Self::Paused => "paused",
            Self::ClockSet => "clock-set",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let all = [
            Self::PcOff,
            Self::Asleep,
            Self::NotRunning,
            Self::Paused,
            Self::ClockSet,
        ];
        all.into_iter().find(|kind| kind.name() == name)
    }
}

/// The times in which the program ran. It goes on while the PC sleeps and while the history is
/// paused. The stretches come in the order in which they were recorded.
pub(super) fn runs(stretches: &[Stretch], range: TimeRange) -> Vec<TimeRange> {
    let mut runs: Vec<TimeRange> = Vec::new();
    for stretch in stretches {
        match runs.last_mut() {
            Some(run) if matches!(stretch.began, Began::Woke | Began::Resumed) => {
                run.end = run.end.max(stretch.end);
            }
            _ => runs.push(TimeRange {
                start: stretch.start,
                end: stretch.end,
            }),
        }
    }
    united(runs, range)
}

/// Why there is nothing between the stretches. About the time after the last one it says nothing:
/// the program may be running, and its newest data may not be here yet.
pub(super) fn gaps(stretches: &[Stretch], range: TimeRange) -> Vec<Gap> {
    let recorded = stretches.iter().map(|stretch| TimeRange {
        start: stretch.start,
        end: stretch.end,
    });
    let always = TimeRange {
        start: i64::MIN,
        end: i64::MAX,
    };
    let mut gaps = Vec::new();
    let mut from = range.start;
    for next in united(recorded.collect(), always) {
        if from < next.start {
            let gap = TimeRange {
                start: from,
                end: next.start,
            };
            explain(gap, stretches, &mut gaps);
        }
        from = next.end;
    }
    let inside = |mut gap: Gap| {
        gap.range.start = gap.range.start.max(range.start);
        gap.range.end = gap.range.end.min(range.end);
        (gap.range.start < gap.range.end).then_some(gap)
    };
    gaps.into_iter().filter_map(inside).collect()
}

fn explain(gap: TimeRange, stretches: &[Stretch], gaps: &mut Vec<Gap>) {
    let mut add = |start, end, why| {
        if start < end {
            let range = TimeRange { start, end };
            gaps.push(Gap { range, why });
        }
    };
    // The stretch after the gap knows how it began. With a clock that was set back there can be
    // several; the one that was recorded last is right.
    let next = stretches.iter().rposition(|one| one.start == gap.end);
    let why = match next.map(|next| stretches[next].began) {
        Some(Began::Woke) => GapKind::Asleep,
        Some(Began::Resumed) => GapKind::Paused,
        Some(Began::ClockSet) => GapKind::ClockSet,
        Some(Began::Start) | None => GapKind::NotRunning,
    };
    let before = next.and_then(|next| stretches[..next].last());
    let windows_started = next.and_then(|next| stretches[next].windows_started);
    match (why, before, windows_started) {
        (GapKind::NotRunning, Some(before), Some(started)) if !before.quit => {
            let started = started.clamp(gap.start, gap.end);
            add(gap.start, started, GapKind::PcOff);
            add(started, gap.end, GapKind::NotRunning);
        }
        _ => add(gap.start, gap.end, why),
    }
}

/// The parts inside of `range`, in the order of time, with those joined that touch each other.
fn united(mut times: Vec<TimeRange>, range: TimeRange) -> Vec<TimeRange> {
    times.sort_by_key(|time| time.start);
    let mut united: Vec<TimeRange> = Vec::new();
    for time in times {
        let start = time.start.max(range.start);
        let end = time.end.min(range.end);
        if start >= end {
            continue;
        }
        match united.last_mut() {
            Some(before) if start <= before.end => before.end = before.end.max(end),
            _ => united.push(TimeRange { start, end }),
        }
    }
    united
}

/// Notices when a stretch ends and the next one begins.
#[derive(Clone, Debug, Default)]
pub(super) struct Stretches {
    current: Option<(u64, Stretch)>,
    last: Option<Mono>,
    next_number: u64,
    paused: bool,
    changed: BTreeMap<u64, Stretch>,
}

/// What a new frame says about the time since the last one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment<'a> {
    pub(super) now: Mono,
    pub(super) second: i64,
    /// There are no rates yet.
    pub(super) starts: bool,
    pub(super) clock_was_set: bool,
    pub(super) windows_started: Option<i64>,
    pub(super) missing: &'a [SignalId],
}

impl Stretches {
    /// A shorter sleep leaves no gap that anybody could see.
    const NAP: Duration = Duration::from_secs(5);

    /// `true` if the time before this moment belongs to another stretch.
    pub(super) fn push(&mut self, moment: &Moment<'_>) -> bool {
        let is_first = self.current.is_none();
        let passed = self.last.map(|last| moment.now.since(last));
        self.last = Some(moment.now);
        let slept = passed.is_some_and(|passed| {
            passed > super::readings::LONGEST || (moment.starts && passed > Self::NAP)
        });
        let began = match &self.current {
            None => Some(Began::Start),
            Some(_) if self.paused => Some(Began::Resumed),
            Some(_) if slept => Some(Began::Woke),
            Some(_) if moment.clock_was_set => Some(Began::ClockSet),
            Some(_) => None,
        };
        self.paused = false;
        if let Some(began) = began {
            let number = self.next_number;
            self.next_number += 1;
            let stretch = Stretch {
                start: moment.second,
                end: moment.second,
                began,
                windows_started: moment.windows_started,
                quit: false,
                missing: Vec::new(),
            };
            self.current = Some((number, stretch));
        }
        if let Some((number, current)) = &mut self.current {
            current.end = current.end.max(moment.second.saturating_add(1));
            // It can take a moment until this is known.
            current.windows_started = current.windows_started.or(moment.windows_started);
            for id in moment.missing {
                if let Err(place) = current.missing.binary_search(id) {
                    current.missing.insert(place, *id);
                }
            }
            self.changed.insert(*number, current.clone());
        }
        began.is_some() && !is_first
    }

    pub(super) fn pause(&mut self) {
        self.paused = self.current.is_some();
    }

    pub(super) fn quit(&mut self) {
        if let Some((number, current)) = &mut self.current {
            current.quit = true;
            self.changed.insert(*number, current.clone());
        }
    }

    /// Those that are new or longer than at the last call, with their numbers.
    pub(super) fn take(&mut self) -> BTreeMap<u64, Stretch> {
        std::mem::take(&mut self.changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stretch(start: i64, end: i64, began: Began) -> Stretch {
        Stretch {
            start,
            end,
            began,
            windows_started: None,
            quit: false,
            missing: Vec::new(),
        }
    }

    fn range(start: i64, end: i64) -> TimeRange {
        TimeRange { start, end }
    }

    fn kinds(stretches: &[Stretch], start: i64, end: i64) -> Vec<(i64, i64, GapKind)> {
        let gaps = gaps(stretches, range(start, end));
        let gaps = gaps
            .iter()
            .map(|gap| (gap.range.start, gap.range.end, gap.why));
        gaps.collect()
    }

    #[test]
    fn every_gap_has_its_own_reason() {
        let mut morning = stretch(1000, 1100, Began::Start);
        morning.windows_started = Some(900);
        let list = [
            stretch(100, 200, Began::Start),
            stretch(300, 400, Began::Woke),
            stretch(500, 600, Began::Resumed),
            morning,
            stretch(1150, 1200, Began::ClockSet),
        ];
        use GapKind::{Asleep, ClockSet, NotRunning, Paused, PcOff};
        assert_eq!(
            kinds(&list, 50, 2000),
            [
                (50, 100, NotRunning),
                (200, 300, Asleep),
                (400, 500, Paused),
                (600, 900, PcOff),
                (900, 1000, NotRunning),
                (1100, 1150, ClockSet),
            ]
        );
        assert_eq!(
            runs(&list, range(50, 2000)),
            [range(100, 600), range(1000, 1100), range(1150, 1200)]
        );
        // Only what lies inside.
        assert_eq!(kinds(&list, 150, 250), [(200, 250, Asleep)]);
        assert_eq!(runs(&list, range(150, 250)), [range(150, 250)]);
        assert_eq!(runs(&list, range(700, 800)), []);
    }

    #[test]
    fn after_the_user_closed_it_nobody_knows_about_the_pc() {
        let mut first = stretch(0, 100, Began::Start);
        first.quit = true;
        let mut second = stretch(500, 600, Began::Start);
        second.windows_started = Some(400);
        let gaps = kinds(&[first, second], 0, 600);
        assert_eq!(gaps, [(100, 500, GapKind::NotRunning)]);
    }

    #[test]
    fn a_clock_that_was_set_back_gives_no_gap_and_one_run() {
        let list = [
            stretch(1000, 2000, Began::Start),
            stretch(1500, 2500, Began::ClockSet),
        ];
        assert_eq!(kinds(&list, 1000, 2500), []);
        assert_eq!(runs(&list, range(0, 3000)), [range(1000, 2500)]);
    }

    #[test]
    fn a_late_frame_is_no_sleep() {
        let mut stretches = Stretches::default();
        let mut push = |now, starts| {
            stretches.push(&Moment {
                now: Mono(now),
                second: (now / 1000) as i64,
                starts,
                clock_was_set: false,
                windows_started: None,
                missing: &[],
            });
            stretches.take()
        };
        push(1000, true);
        push(2000, false);
        assert_eq!(push(60_000, false).len(), 1);
        // A source that failed has no rate for a moment either.
        assert!(push(61_000, true).contains_key(&0));
        let woke = push(90_000, true);
        assert_eq!(woke[&1].began, Began::Woke);
        assert_eq!((woke[&1].start, woke[&1].end), (90, 91));
    }
}
