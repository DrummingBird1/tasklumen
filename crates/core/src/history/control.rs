//! What the settings can do with the history (`system-surfaces.md` 2.3, `rules.md` 8), and what
//! the pages App history (`system-pages.md` 2.1) and Look back (`system-surfaces.md` 2.2) read of it.

use super::{AppTotal, Bucket, Gap, HistoryRead, MemStore, StoredVerdict, TIERS, TimeRange};
use std::sync::{Mutex, PoisonError};

/// What the page App history shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppHistory {
    /// What every app used in the whole days asked for, each app once.
    pub apps: Vec<AppTotal>,
    /// When the oldest data begins, in seconds since 1970, UTC. `None`: nothing was recorded.
    pub since: Option<i64>,
}

/// What the page Look back shows of a time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LookBack {
    /// The length of a bucket: [`Self::step_for`] the time.
    pub step_s: u32,
    /// The whole buckets inside of the time, the oldest first. One in which nothing was measured is
    /// not here.
    pub buckets: Vec<Bucket>,
    /// The headlines with a part in the time, the oldest first.
    pub verdicts: Vec<StoredVerdict>,
    /// Why nothing was recorded in a part of it. About the time after the newest data it says
    /// nothing.
    pub gaps: Vec<Gap>,
    /// Up to when there is data, in seconds since 1970, UTC.
    pub until: Option<i64>,
}

impl LookBack {
    /// Minutes, while the tier of minutes keeps all of the time; else the next tier, of 5 minutes.
    pub fn step_for(range: TimeRange) -> u32 {
        let length = range.end.saturating_sub(range.start);
        let minutes = TIERS.iter().skip_while(|tier| tier.step_s < 60);
        let mut kept = minutes
            .clone()
            .filter(|tier| i64::from(tier.kept_s) >= length);
        let coarsest = minutes.last().map_or(60, |tier| tier.step_s);
        kept.next().map_or(coarsest, |tier| tier.step_s)
    }

    /// Asks a store. Only the store knows why it has gaps, so it gives them.
    pub fn read(store: &impl HistoryRead, range: TimeRange, gaps: Vec<Gap>) -> Self {
        let step_s = Self::step_for(range);
        Self {
            step_s,
            buckets: store.buckets(step_s, range),
            verdicts: store.verdicts(range),
            gaps,
            until: store.recorded_until(),
        }
    }
}

/// How long the history may be kept, as Settings offers it. The longest is the default.
pub const KEEP_DAYS: [u32; 3] = [1, 7, 30];

/// The history as the settings show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryState {
    /// Whether a history is kept on this PC. Off: nothing is kept, and the file is deleted.
    pub keep: bool,
    /// One of [`KEEP_DAYS`].
    pub keep_days: u32,
    /// The size of the file, with the part that holds its newest changes. `None` while there is no
    /// file or nobody has looked yet.
    pub file_bytes: Option<u64>,
    /// What came of the last deletion, also of the one that turning off does.
    pub erasing: Erasing,
    /// Until when nothing is recorded, in seconds since 1970, UTC. A time that has passed means
    /// nothing: the history goes on by itself then.
    pub paused_until: Option<i64>,
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            keep: true,
            keep_days: 30,
            file_bytes: None,
            erasing: Erasing::None,
            paused_until: None,
        }
    }
}

/// A deletion that the user asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Erasing {
    #[default]
    None,
    /// Something deleted is still in the file, for example because another program reads it.
    Running,
    /// The file was really rewritten.
    Done,
}

/// What the user wants deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deletion {
    LastHour,
    /// The last 24 hours.
    LastDay,
    All,
}

/// The way from the settings to the history. Nothing here waits: whatever touches the file runs
/// elsewhere, and [`HistoryState::erasing`] says when it is done.
pub trait HistoryControl: Send + Sync {
    fn state(&self) -> HistoryState;

    /// Off deletes the file at once. On begins a new one.
    fn set_keep(&self, keep: bool);

    /// One of [`KEEP_DAYS`]; anything else is ignored. What is older is deleted.
    fn keep_for(&self, days: u32);

    fn delete(&self, what: Deletion);

    /// `Some`: nothing is recorded until then (`rules.md` 8), and Look back shows a gap. `None`:
    /// the history goes on now. Ignored while the history is off.
    fn pause(&self, until: Option<i64>);

    /// What every app used in the whole days that touch this time. The answer can take a moment:
    /// never ask on the thread of the window. Nothing while the history is off.
    fn apps(&self, range: TimeRange) -> AppHistory;

    /// What happened in this time. The same: never on the thread of the window, nothing while off.
    fn look_back(&self, range: TimeRange) -> LookBack;
}

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

/// A history that has no file: in the demo and in tests. A deletion is done at once.
#[derive(Debug, Default)]
pub struct NoFile {
    state: Mutex<HistoryState>,
    /// What the demo shows of the past.
    past: Option<MemStore>,
}

impl NoFile {
    /// With a store that the demo fills, so that its pages of the past have something to show.
    pub fn with_past(store: MemStore) -> Self {
        Self {
            state: Mutex::default(),
            past: Some(store),
        }
    }

    fn change(&self, change: impl FnOnce(&mut HistoryState)) {
        change(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl HistoryControl for NoFile {
    fn state(&self) -> HistoryState {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_keep(&self, keep: bool) {
        self.change(|state| {
            if state.keep && !keep {
                state.erasing = Erasing::Done;
            } else if keep {
                state.erasing = Erasing::None;
            }
            state.keep = keep;
            state.paused_until = None;
        });
        if let Some(store) = self.past.as_ref().filter(|_| !keep) {
            store.forget_all();
            store.resume();
        }
    }

    fn pause(&self, until: Option<i64>) {
        let mut paused = false;
        self.change(|state| {
            if state.keep {
                state.paused_until = until;
                paused = until.is_some();
            }
        });
        if let Some(store) = &self.past {
            if paused {
                store.pause();
            } else {
                store.resume();
            }
        }
    }

    fn keep_for(&self, days: u32) {
        if KEEP_DAYS.contains(&days) {
            self.change(|state| state.keep_days = days);
            if let Some(store) = &self.past {
                store.keep_for(days.saturating_mul(DAY as u32));
            }
        }
    }

    fn delete(&self, what: Deletion) {
        self.change(|state| state.erasing = Erasing::Done);
        let Some(store) = &self.past else {
            return;
        };
        let back = match what {
            Deletion::LastHour => HOUR,
            Deletion::LastDay => DAY,
            Deletion::All => return store.forget_all(),
        };
        if let Some(until) = store.recorded_until() {
            store.forget(TimeRange {
                start: until - back,
                end: i64::MAX,
            });
        }
    }

    fn apps(&self, range: TimeRange) -> AppHistory {
        match &self.past {
            Some(store) if self.state().keep => AppHistory {
                apps: store.app_totals(range),
                since: store
                    .runs(TimeRange {
                        start: i64::MIN,
                        end: i64::MAX,
                    })
                    .first()
                    .map(|run| run.start),
            },
            _ => AppHistory::default(),
        }
    }

    fn look_back(&self, range: TimeRange) -> LookBack {
        match &self.past {
            Some(store) if self.state().keep => LookBack::read(store, range, store.gaps(range)),
            _ => LookBack::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_off_deletes_and_only_offered_lengths_are_taken() {
        let control = NoFile::default();
        assert_eq!(control.state(), HistoryState::default());
        control.keep_for(3);
        assert_eq!(control.state().keep_days, 30);
        control.keep_for(7);
        assert_eq!(control.state().keep_days, 7);
        control.set_keep(false);
        assert_eq!(control.state().erasing, Erasing::Done);
        control.set_keep(true);
        assert_eq!(control.state().erasing, Erasing::None);
        control.delete(Deletion::LastHour);
        assert_eq!(control.state().erasing, Erasing::Done);
    }

    #[test]
    fn a_pause_holds_until_the_history_goes_on_or_is_turned_off() {
        let control = NoFile::default();
        control.pause(Some(1_766_003_600));
        assert_eq!(control.state().paused_until, Some(1_766_003_600));
        control.pause(None);
        assert_eq!(control.state().paused_until, None);
        control.pause(Some(1_766_003_600));
        control.set_keep(false);
        assert_eq!(control.state().paused_until, None);
        control.pause(Some(1_766_003_600));
        assert_eq!(
            control.state().paused_until,
            None,
            "nothing to pause while off"
        );
    }

    #[test]
    fn the_demo_shows_its_past_until_it_is_deleted_or_turned_off() {
        let start = 1_766_000_000;
        let probe = crate::sim::SimProbe::new(crate::sim::Story::Calm, 7, start);
        let week = TimeRange {
            start: start - 7 * DAY,
            end: start,
        };
        assert_eq!(NoFile::default().apps(week), AppHistory::default());

        let control = NoFile::with_past(MemStore::with_past(probe.past()));
        let shown = control.apps(week);
        assert!(shown.apps.len() > 5, "{} apps", shown.apps.len());
        assert!(shown.since.is_some_and(|since| since < start));
        control.delete(Deletion::All);
        assert!(control.apps(week).apps.is_empty());

        let control = NoFile::with_past(MemStore::with_past(probe.past()));
        control.set_keep(false);
        assert_eq!(control.apps(week), AppHistory::default());
        control.set_keep(true);
        assert!(
            control.apps(week).apps.is_empty(),
            "turning off forgot the past"
        );
    }

    #[test]
    fn look_back_reads_minutes_for_a_week_and_five_minutes_beyond() {
        let last = |span: i64| TimeRange {
            start: 1_000_000 - span,
            end: 1_000_000,
        };
        for (span, step) in [(HOUR, 60), (DAY, 60), (7 * DAY, 60), (30 * DAY, 300)] {
            assert_eq!(LookBack::step_for(last(span)), step, "{span} s");
        }

        let start = 1_766_000_000;
        let probe = crate::sim::SimProbe::new(crate::sim::Story::CpuHog, 7, start);
        let control = NoFile::with_past(MemStore::with_past(probe.past()));
        let around = |span| TimeRange {
            start: start - span,
            end: start,
        };
        let day = control.look_back(around(DAY));
        assert_eq!(day.step_s, 60);
        assert!(day.buckets.len() > 600, "{} minutes", day.buckets.len());
        assert!(
            day.until
                .is_some_and(|until| (start - 600..start + 600).contains(&until))
        );
        let month = control.look_back(around(30 * DAY));
        assert_eq!(month.step_s, 300);
        assert!(month.buckets.len() > 2000, "{}", month.buckets.len());
        assert!(month.verdicts.len() >= 9 && !month.gaps.is_empty());

        control.set_keep(false);
        assert_eq!(control.look_back(around(DAY)), LookBack::default());
    }

    #[test]
    fn a_gap_is_found_again_by_its_name() {
        use super::super::GapKind;
        for kind in [
            GapKind::PcOff,
            GapKind::Asleep,
            GapKind::NotRunning,
            GapKind::Paused,
            GapKind::ClockSet,
        ] {
            assert_eq!(GapKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(GapKind::from_name("off"), None);
    }
}
