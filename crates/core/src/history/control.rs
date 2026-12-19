//! What the settings can do with the history (`system-surfaces.md` 2.3, `rules.md` 8), and what
//! the page App history reads of it (`system-pages.md` 2.1).

use super::{AppTotal, HistoryRead, MemStore, TimeRange};
use std::sync::{Mutex, PoisonError};

/// What the page App history shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppHistory {
    /// What every app used in the whole days asked for, each app once.
    pub apps: Vec<AppTotal>,
    /// When the oldest data begins, in seconds since 1970, UTC. `None`: nothing was recorded.
    pub since: Option<i64>,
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
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            keep: true,
            keep_days: 30,
            file_bytes: None,
            erasing: Erasing::None,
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

    /// What every app used in the whole days that touch this time. The answer can take a moment:
    /// never ask on the thread of the window. Nothing while the history is off.
    fn apps(&self, range: TimeRange) -> AppHistory;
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
        });
        if let Some(store) = self.past.as_ref().filter(|_| !keep) {
            store.forget_all();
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
}
