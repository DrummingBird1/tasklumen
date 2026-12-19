//! A history that is gone when the program ends: for the demo, for users who turn the history off,
//! and when the file cannot be used.
//!
//! The store with a file has one of these too, for everything that is not in the file yet.

mod memory;
#[cfg(test)]
mod tests;

use super::{
    AppTotal, AppUse, Bucket, HistoryRead, HistorySink, Metric, Past, Resource, Series,
    StoredVerdict, TimeRange, UserMark,
    downsample::{Gap, Part, Stretch},
};
use crate::{
    model::{AppKey, Mono},
    rules::{Frame, Verdict},
};
use memory::{Memory, Unsaved};
use std::{
    borrow::Cow,
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// A clone is another way to the same store. So one can be filled while the other is read.
#[derive(Clone, Debug, Default)]
pub struct MemStore(Arc<Mutex<Memory>>);

impl MemStore {
    /// A store that begins with a past. The pieces of each kind come in the order of time, and all
    /// of them lie before the first frame.
    pub fn with_past(past: impl IntoIterator<Item = Past>) -> Self {
        Self(Arc::new(Mutex::new(Memory::with_past(past))))
    }

    /// Why nothing was recorded, for every gap in this time.
    pub fn gaps(&self, range: TimeRange) -> Vec<Gap> {
        self.lock().gaps(range)
    }

    /// Until [`Self::resume`], nothing that comes in is recorded.
    pub fn pause(&self) {
        self.lock().pause();
    }

    pub fn resume(&self) {
        self.lock().resume();
    }

    /// The user ends the program. What the PC does afterwards, nobody can know.
    pub fn quit(&self) {
        self.lock().quit();
    }

    /// Nothing is kept longer than this.
    pub fn keep_for(&self, seconds: u32) {
        self.lock().keep_for(seconds);
    }

    /// Replaces the list of the apps that are recorded only in the sum of all others, also for the
    /// time that is already over.
    pub fn leave_out(&self, apps: BTreeSet<AppKey>) {
        self.lock().leave_out(apps);
    }

    /// Drops everything that touches this time. What has no finer parts is dropped whole.
    pub fn forget(&self, range: TimeRange) {
        self.lock().forget(range);
    }

    pub fn forget_all(&self) {
        self.lock().forget_all();
    }

    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// For the store with a file.
impl MemStore {
    /// The buckets of one tier that touch this time, the oldest first, also those that are not over.
    pub fn parts(&self, step_s: u32, range: TimeRange) -> Vec<Part> {
        let memory = self.lock();
        let parts = memory.parts(step_s, range).into_iter();
        parts.map(Cow::into_owned).collect()
    }

    /// What the file does not have yet, or only in an older state. After that comes either
    /// [`Self::saved`] or [`Self::not_saved`].
    pub fn unsaved(&self) -> Unsaved {
        self.lock().unsaved()
    }

    /// The file has all of it, so only the finest tier stays here: the file does not have its apps.
    ///
    /// Returns the length and the beginning of the buckets, apart from those of the finest tier,
    /// about which something is still here. Their parts come again with everything that was recorded
    /// since now, and with all that this one had. So the file has to add them to what it had before.
    pub fn saved(&self, unsaved: &Unsaved) -> BTreeSet<(u32, i64)> {
        self.lock().saved(unsaved)
    }

    pub fn not_saved(&self) {
        self.lock().not_saved();
    }

    /// The headlines that are here, with their numbers.
    pub fn numbered_verdicts(&self) -> Vec<(u64, StoredVerdict)> {
        self.lock().numbered_verdicts()
    }

    /// The times of recording that are here, with their numbers.
    pub fn numbered_stretches(&self) -> Vec<(u64, Stretch)> {
        self.lock().numbered_stretches()
    }

    /// The totals of every day that touches this time, as far as they are here.
    pub fn days(&self, range: TimeRange) -> Vec<AppTotal> {
        self.lock().days(range)
    }
}

impl HistorySink for MemStore {
    fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict) {
        self.lock().push(frame, verdict);
    }

    fn user_marked(&mut self, at: Mono, what: UserMark) {
        self.lock().user_marked(at, what);
    }
}

impl HistoryRead for MemStore {
    fn series(&self, metric: Metric, range: TimeRange, max_points: u32) -> Series {
        let memory = self.lock();
        let grid = Part::grid(range, memory.until().unwrap_or(range.end), max_points);
        Part::series(&memory.tiers(grid.range), metric, grid)
    }

    fn app_series(&self, app: &AppKey, by: Resource, range: TimeRange, max_points: u32) -> Series {
        let memory = self.lock();
        let grid = Part::grid(range, memory.until().unwrap_or(range.end), max_points);
        Part::app_series(&memory.tiers(grid.range), app, by, grid)
    }

    fn top_apps(&self, range: TimeRange, by: Resource, n: u8) -> Vec<AppUse> {
        Part::top_apps(&self.lock().tiers(range), range, by, n)
    }

    fn app_totals(&self, range: TimeRange) -> Vec<AppTotal> {
        Part::add_up(self.lock().days(range))
    }

    fn verdicts(&self, range: TimeRange) -> Vec<StoredVerdict> {
        self.lock().verdicts(range)
    }

    fn buckets(&self, step_s: u32, range: TimeRange) -> Vec<Bucket> {
        let memory = self.lock();
        Part::whole_inside(&memory.parts(step_s, range), range)
    }

    fn runs(&self, range: TimeRange) -> Vec<TimeRange> {
        self.lock().runs(range)
    }

    fn recorded_until(&self) -> Option<i64> {
        self.lock().until()
    }
}
