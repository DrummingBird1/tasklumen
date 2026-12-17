//! What a store has in memory.

use crate::{
    history::{
        AppTotal, DAY, Downsampler, Past, StoredVerdict, TIERS, TimeRange, UserMark,
        downsample::{Began, Gap, Part, Stretch},
    },
    model::{AppKey, Mono},
    rules::{Frame, Verdict},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

/// Seconds since 1970 on a clock that nobody can set: it begins with the time of the first frame,
/// and then it counts how long the PC runs. The age of everything in memory counts by it, because
/// the calendar of the PC can be wrong for a while.
type Steady = i64;

#[derive(Debug)]
pub(super) struct Memory {
    recent: Downsampler,
    /// The buckets that are over, for each of the [`TIERS`], by their beginning.
    parts: [BTreeMap<i64, Kept<Part>>; TIERS.len()],
    verdicts: BTreeMap<Number, Kept<StoredVerdict>>,
    stretches: BTreeMap<Number, Kept<Stretch>>,
    /// What the apps used on the day that begins at this time.
    days: BTreeMap<i64, Kept<Vec<AppTotal>>>,
    /// The same, while it is being written to a file.
    days_on_the_way: BTreeMap<i64, Vec<AppTotal>>,

    /// The number of the last change. Every change has a higher one than those before it.
    change: u64,
    /// Everything up to this change is in a file.
    saved: u64,
    /// Both clocks at the first frame.
    first: Option<(Mono, i64)>,
    now: Steady,
    cleaned: Steady,
    /// Nothing is kept longer than this, in seconds.
    longest_s: u32,
    paused: bool,
}

#[derive(Debug)]
struct Kept<T> {
    what: T,
    since: Steady,
    change: u64,
}

/// The order in which something was recorded. A past that somebody made up comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Number {
    Past(u64),
    Recorded(u64),
}

/// What a file does not have yet, or only in an older state.
#[derive(Debug)]
pub struct Unsaved {
    /// Of every tier, also the buckets that are not over yet. Each has all that was recorded since
    /// the last time that it was saved and over.
    pub parts: Vec<Part>,
    /// With a number that stays the same when the verdict changes.
    pub verdicts: Vec<(u64, StoredVerdict)>,
    pub stretches: Vec<(u64, Stretch)>,
    /// With the beginning of the day. To be added to what the file has.
    pub days: Vec<(i64, AppTotal)>,
    /// The second of the last frame.
    pub until: Option<i64>,
    change: u64,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            recent: Downsampler::default(),
            parts: Default::default(),
            verdicts: BTreeMap::new(),
            stretches: BTreeMap::new(),
            days: BTreeMap::new(),
            days_on_the_way: BTreeMap::new(),
            change: 0,
            saved: 0,
            first: None,
            now: 0,
            cleaned: 0,
            longest_s: TIERS[TIERS.len() - 1].kept_s,
            paused: false,
        }
    }
}

impl Memory {
    /// So often it looks for what is too old, in seconds.
    const CLEAN_EVERY: i64 = 60;

    pub(super) fn with_past(past: impl IntoIterator<Item = Past>) -> Self {
        let mut memory = Self::default();
        for (number, piece) in (0..).zip(past) {
            let number = Number::Past(number);
            match piece {
                Past::Bucket {
                    step_s,
                    bucket,
                    apps,
                } => {
                    let part = Part::of_past(step_s, &bucket, &apps);
                    memory.now = part.end();
                    memory.insert(part);
                }
                Past::Day { start, total } => {
                    memory.now = start + i64::from(DAY);
                    memory.add_days([(start, total)]);
                }
                Past::Verdict(verdict) => {
                    memory.now = verdict.t_end.unwrap_or(verdict.t_start);
                    let verdict = memory.kept(verdict);
                    memory.verdicts.insert(number, verdict);
                }
                Past::Run(time) => {
                    memory.now = time.end;
                    let began = Began::Start as i64;
                    let stretch = Downsampler::stretch(time, began, None, false);
                    let stretch = memory.kept(stretch);
                    memory.stretches.insert(number, stretch);
                }
            }
        }
        memory
    }

    pub(super) fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict) {
        if self.paused {
            return;
        }
        let (at, second) = *self.first.get_or_insert((frame.now, frame.unix_s));
        self.now = second.saturating_add_unsigned(frame.now.since(at).as_secs());
        self.recent.push(frame, verdict);
        self.take();
        if self.now.saturating_sub(self.cleaned) >= Self::CLEAN_EVERY {
            self.clean();
        }
    }

    pub(super) fn user_marked(&mut self, at: Mono, what: UserMark) {
        if !self.paused {
            self.recent.user_marked(at, what);
            self.take();
        }
    }

    pub(super) fn pause(&mut self) {
        self.paused = true;
        self.recent.pause();
        self.take();
    }

    pub(super) fn resume(&mut self) {
        self.paused = false;
    }

    pub(super) fn quit(&mut self) {
        self.recent.quit();
        self.take();
    }

    fn kept<T>(&mut self, what: T) -> Kept<T> {
        self.change += 1;
        Kept {
            what,
            since: self.now,
            change: self.change,
        }
    }

    /// Takes over what the downsampler has finished.
    fn take(&mut self) {
        while let Some(part) = self.recent.next() {
            self.insert(part);
        }
        for (number, verdict) in self.recent.take_verdicts() {
            let verdict = self.kept(verdict);
            self.verdicts.insert(Number::Recorded(number), verdict);
        }
        for (number, stretch) in self.recent.take_stretches() {
            let stretch = self.kept(stretch);
            self.stretches.insert(Number::Recorded(number), stretch);
        }
    }

    fn insert(&mut self, part: Part) {
        let mut kept = self.kept(part);
        let mut tiers = TIERS.iter().zip(&mut self.parts);
        if let Some((_, parts)) = tiers.find(|(tier, _)| tier.step_s == kept.what.step_s) {
            if let Some(before) = parts.get(&kept.what.t) {
                kept.what = before.what.merge(&kept.what);
            }
            parts.insert(kept.what.t, kept);
        }
    }

    fn add_days(&mut self, totals: impl IntoIterator<Item = (i64, AppTotal)>) {
        let mut days: BTreeMap<i64, Vec<AppTotal>> = BTreeMap::new();
        for (start, total) in totals {
            days.entry(start).or_default().push(total);
        }
        for (start, totals) in days {
            let before = self.days.remove(&start).map(|day| day.what);
            let both = before.into_iter().flatten().chain(totals);
            let day = self.kept(Part::add_up(both));
            self.days.insert(start, day);
        }
    }

    fn clean(&mut self) {
        let days = self.recent.take_days();
        self.add_days(days);

        let (now, longest) = (self.now, self.longest_s);
        for (tier, parts) in TIERS.iter().zip(&mut self.parts) {
            drop_old(parts, now, tier.kept_s.min(longest));
        }
        drop_old(&mut self.verdicts, now, longest);
        drop_old(&mut self.stretches, now, longest);
        drop_old(&mut self.days, now, longest);
        self.cleaned = now;
    }

    pub(super) fn keep_for(&mut self, seconds: u32) {
        self.longest_s = seconds;
        self.clean();
    }

    pub(super) fn leave_out(&mut self, keys: BTreeSet<AppKey>) {
        let is_hidden = |key: &AppKey| keys.contains(key);
        for part in self.parts.iter_mut().flat_map(BTreeMap::values_mut) {
            part.what.leave_out(is_hidden);
        }
        self.verdicts.retain(|_, verdict| {
            let app = verdict.what.app.as_ref();
            !app.is_some_and(|(key, _)| is_hidden(key))
        });
        let days = self.days.values_mut().map(|day| &mut day.what);
        for day in days.chain(self.days_on_the_way.values_mut()) {
            Part::leave_out_of_day(day, is_hidden);
        }
        self.recent.leave_out(keys);
        self.take();
    }

    pub(super) fn forget(&mut self, range: TimeRange) {
        let stretches = self.stretches();
        self.verdicts
            .retain(|_, verdict| !Downsampler::touches(&verdict.what, range, &stretches));
        for parts in &mut self.parts {
            parts.retain(|_, part| !part.what.touches(range));
        }
        self.days.retain(|start, _| !day_touches(*start, range));
        self.days_on_the_way
            .retain(|start, _| !day_touches(*start, range));
        self.recent.forget(range);
    }

    pub(super) fn forget_all(&mut self) {
        let mut recent = std::mem::take(&mut self.recent);
        recent.forget_all();
        *self = Self {
            recent,
            // What is just being written belongs to the time before.
            change: self.change,
            saved: self.change,
            longest_s: self.longest_s,
            paused: self.paused,
            ..Self::default()
        };
    }

    /// The buckets of one tier that touch this time, the oldest first, also those that are not over.
    pub(super) fn parts(&self, step_s: u32, range: TimeRange) -> Vec<Cow<'_, Part>> {
        let mut tiers = TIERS.iter().zip(&self.parts);
        let Some((_, parts)) = tiers.find(|(tier, _)| tier.step_s == step_s) else {
            return Vec::new();
        };
        let from = range.start.saturating_sub(step_s.into());
        let mut all: BTreeMap<i64, Cow<'_, Part>> = parts
            .range(from..from.max(range.end))
            .map(|(t, part)| (*t, Cow::Borrowed(&part.what)))
            .collect();
        for part in self.recent.open(Some(step_s)) {
            let both = all.get(&part.t).map(|before| before.merge(&part));
            all.insert(part.t, Cow::Owned(both.unwrap_or(part)));
        }
        all.into_values()
            .filter(|part| part.touches(range))
            .collect()
    }

    /// The same for all tiers that a question about this time needs.
    pub(super) fn tiers(&self, range: TimeRange) -> Vec<Vec<Cow<'_, Part>>> {
        let tiers = Part::tiers(range, self.until().unwrap_or(range.end)).iter();
        tiers.map(|tier| self.parts(tier.step_s, range)).collect()
    }

    /// The totals of all days that touch this time. One app can be there several times.
    pub(super) fn days(&self, range: TimeRange) -> Vec<AppTotal> {
        let kept = self.days.iter();
        let kept = kept.flat_map(|(start, day)| day.what.iter().map(|total| (*start, total)));
        let on_the_way = self.days_on_the_way.iter();
        let on_the_way =
            on_the_way.flat_map(|(start, day)| day.iter().map(|total| (*start, total)));
        let mut totals: Vec<_> = kept
            .chain(on_the_way)
            .filter(|(start, _)| day_touches(*start, range))
            .map(|(_, total)| total.clone())
            .collect();
        let newest = self.recent.days().into_iter();
        totals.extend(
            newest
                .filter(|(start, _)| day_touches(*start, range))
                .map(|(_, total)| total),
        );
        totals
    }

    pub(super) fn verdicts(&self, range: TimeRange) -> Vec<StoredVerdict> {
        let stretches = self.stretches();
        let verdicts = self.verdicts.values().map(|verdict| &verdict.what);
        let mut verdicts: Vec<_> = verdicts
            .filter(|verdict| Downsampler::touches(verdict, range, &stretches))
            .cloned()
            .collect();
        verdicts.sort_by_key(|verdict| verdict.t_start);
        verdicts
    }

    fn stretches(&self) -> Vec<Stretch> {
        let stretches = self.stretches.values();
        stretches.map(|stretch| stretch.what.clone()).collect()
    }

    pub(super) fn runs(&self, range: TimeRange) -> Vec<TimeRange> {
        Downsampler::runs(&self.stretches(), range)
    }

    pub(super) fn gaps(&self, range: TimeRange) -> Vec<Gap> {
        Downsampler::gaps(&self.stretches(), range)
    }

    pub(super) fn until(&self) -> Option<i64> {
        let past = || {
            let ends = self.parts.iter().filter_map(BTreeMap::last_key_value);
            ends.map(|(_, part)| part.what.end()).max()
        };
        self.recent.until().or_else(past)
    }

    pub(super) fn unsaved(&mut self) -> Unsaved {
        let always = TimeRange {
            start: i64::MIN,
            end: i64::MAX,
        };
        let finest = TIERS[0].step_s;
        // After the clock was set back, a second can be open and also be among the older ones.
        let open: BTreeSet<_> = self.recent.open(Some(finest)).map(|part| part.t).collect();
        let is_new = |part: &Part| {
            // The other tiers have only what is not saved.
            let kept = self.parts[0].get(&part.t);
            let kept = kept.filter(|_| part.step_s == finest && !open.contains(&part.t));
            kept.is_none_or(|kept| kept.change > self.saved)
        };
        let parts = TIERS
            .iter()
            .flat_map(|tier| self.parts(tier.step_s, always));
        let parts = parts.filter(|part| is_new(part)).map(Cow::into_owned);
        let parts = parts.collect();

        let newest = self.recent.take_days();
        self.add_days(newest);
        for (start, day) in std::mem::take(&mut self.days) {
            let on_the_way = self.days_on_the_way.entry(start).or_default();
            on_the_way.extend(day.what);
        }
        let days = self.days_on_the_way.iter();
        let days = days.flat_map(|(start, day)| day.iter().map(|total| (*start, total.clone())));
        Unsaved {
            parts,
            verdicts: self.numbered_verdicts(),
            stretches: self.numbered_stretches(),
            days: days.collect(),
            until: self.recent.until(),
            change: self.change,
        }
    }

    pub(super) fn numbered_verdicts(&self) -> Vec<(u64, StoredVerdict)> {
        recorded(&self.verdicts)
    }

    pub(super) fn numbered_stretches(&self) -> Vec<(u64, Stretch)> {
        recorded(&self.stretches)
    }

    pub(super) fn saved(&mut self, unsaved: &Unsaved) -> BTreeSet<(u32, i64)> {
        self.saved = self.saved.max(unsaved.change);
        let open = self.recent.open(None);
        let mut here: BTreeSet<_> = open.map(|part| (part.step_s, part.t)).collect();
        for (tier, parts) in TIERS.iter().zip(&mut self.parts).skip(1) {
            // After a pause a bucket can be open again. Then what was recorded before the pause
            // stays too, so that everything since the last time is together.
            parts.retain(|t, part| {
                part.change > unsaved.change || here.contains(&(tier.step_s, *t))
            });
            here.extend(parts.keys().map(|t| (tier.step_s, *t)));
        }
        self.verdicts
            .retain(|_, verdict| verdict.change > unsaved.change);
        self.stretches
            .retain(|_, stretch| stretch.change > unsaved.change);
        self.days_on_the_way.clear();
        here
    }

    pub(super) fn not_saved(&mut self) {
        let days = std::mem::take(&mut self.days_on_the_way).into_iter();
        self.add_days(days.flat_map(|(start, day)| day.into_iter().map(move |one| (start, one))));
    }
}

fn recorded<T: Clone>(kept: &BTreeMap<Number, Kept<T>>) -> Vec<(u64, T)> {
    let recorded = kept.iter().filter_map(|(number, one)| match number {
        Number::Recorded(number) => Some((*number, one.what.clone())),
        Number::Past(_) => None,
    });
    recorded.collect()
}

fn drop_old<K: Ord, T>(kept: &mut BTreeMap<K, Kept<T>>, now: Steady, longest_s: u32) {
    kept.retain(|_, one| now.saturating_sub(one.since) <= longest_s.into());
}

/// Whether a part of the day that begins at `start` lies in the range. Nobody knows how a day was
/// spread over its hours, so it counts as a whole.
fn day_touches(start: i64, range: TimeRange) -> bool {
    start < range.end && start.saturating_add(DAY.into()) > range.start
}
