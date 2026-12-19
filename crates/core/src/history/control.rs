//! What the settings can do with the history (`system-surfaces.md` 2.3, `rules.md` 8).

use std::sync::{Mutex, PoisonError};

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
}

/// The settings of a history that has no file: in the demo and in tests. A deletion is done at once.
#[derive(Debug, Default)]
pub struct NoFile(Mutex<HistoryState>);

impl NoFile {
    fn change(&self, change: impl FnOnce(&mut HistoryState)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl HistoryControl for NoFile {
    fn state(&self) -> HistoryState {
        self.0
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
    }

    fn keep_for(&self, days: u32) {
        if KEEP_DAYS.contains(&days) {
            self.change(|state| state.keep_days = days);
        }
    }

    fn delete(&self, _: Deletion) {
        self.change(|state| state.erasing = Erasing::Done);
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
}
