//! Turns the samples of every second into rows of 1 s, 10 s, 1 min and 5 min.
//!
//! All four are made at the same time in memory, so a store never has to read its file to make a
//! coarser one. A row says for how many of its seconds something was measured.

mod answers;
mod apps;
mod clock;
mod columns;
mod days;
mod episodes;
mod part;
mod readings;
mod stretches;
mod sums;
#[cfg(test)]
pub(super) mod testing;
#[cfg(test)]
mod tests;

pub(super) use part::Part;
pub(super) use stretches::{Began, Stretch};
pub use stretches::{Gap, GapKind};

use super::{AppTotal, Resource, StoredVerdict, TIERS, TimeRange, UserMark};
use crate::{
    model::{AppKey, Mono},
    rules::{Frame, Verdict},
};
use apps::{Apps, Counters};
use clock::Clock;
use columns::Column;
use days::{DAY, Days};
use episodes::Episodes;
use readings::{Reading, Readings, Span, Sweep};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use stretches::{Moment, Stretches};
use sums::{Sums, Value};

/// The same for the store in memory and the one with a file.
///
/// As an iterator it hands out the parts that are finished. One bucket can come in several parts,
/// see [`Part::merge`]. Verdicts, days and times of recording have methods of their own, because
/// they can still change.
#[derive(Clone, Debug, Default)]
pub struct Downsampler {
    clock: Clock,
    readings: Readings,
    apps: Apps,
    counters: Counters,
    /// For each of the [`TIERS`], by the beginning of the bucket.
    open: [BTreeMap<i64, Sums>; TIERS.len()],
    done: VecDeque<Part>,
    days: Days,
    episodes: Episodes,
    stretches: Stretches,
    /// The second of the last frame.
    until: Option<i64>,
}

impl Iterator for Downsampler {
    type Item = Part;

    fn next(&mut self) -> Option<Part> {
        self.done.pop_front()
    }
}

impl Downsampler {
    /// A bucket stays open for so long after its end. A source that is read every 10 s, or four
    /// times less often while it costs too much, says something about a time that is over.
    const PATIENCE_S: i64 = 45;

    pub fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict) {
        let clock_was_set = self.clock.set(frame.now, frame.unix_s);
        if clock_was_set {
            self.finish(|_| true);
        }
        let news = self.readings.read(frame);
        let windows_started = frame.last_start.value();
        let was_interrupted = self.stretches.push(&Moment {
            now: frame.now,
            second: frame.unix_s,
            starts: news.starts,
            clock_was_set,
            windows_started: windows_started.and_then(|start| self.clock.seconds(*start)),
            missing: &verdict.missing,
        });
        if let Some(before) = self.until.replace(frame.unix_s)
            && was_interrupted
        {
            // Nobody saw what happened to the headline in between.
            self.episodes.end(before);
        }
        for reading in &news.system {
            self.add(reading);
        }
        self.add_apps(frame, news.sweep);
        let second = frame.unix_s;
        self.episodes.push(frame.now, second, verdict, &self.apps);
        self.finish(|end| end + Self::PATIENCE_S <= second);
    }

    pub fn user_marked(&mut self, at: Mono, what: UserMark) {
        // Before the first frame there is no sentence that the user could mean.
        if let Some(second) = self.clock.seconds(at) {
            self.episodes.mark(at, second, what);
        }
    }

    fn add(&mut self, reading: &Reading) {
        for (tier, open) in TIERS.iter().zip(&mut self.open) {
            for piece in self.clock.pieces(reading.span, tier.step_s) {
                let sums = open.entry(piece.t).or_default();
                for value in &reading.values {
                    sums.add(value, piece.ms);
                }
            }
        }
    }

    fn add_apps(&mut self, frame: &Frame<'_>, sweep: Sweep) {
        let (Some(procs), Some(table)) = (frame.procs, frame.apps.get()) else {
            return;
        };
        let (usage, groups) = self.apps.usage(table);
        let sources: [(Option<Span>, &[Resource]); 3] = [
            (sweep.list, &[Resource::Cpu, Resource::Memory, Resource::Io]),
            (sweep.gpu, &[Resource::Gpu]),
            (sweep.net, &[Resource::Net]),
        ];
        let pieces = |span: Option<Span>, step_s: u32| {
            let pieces = span.map(|span| self.clock.pieces(span, step_s));
            pieces.into_iter().flatten()
        };
        for (tier, open) in TIERS.iter().zip(&mut self.open) {
            for (span, resources) in sources {
                for piece in pieces(span, tier.step_s) {
                    let sums = open.entry(piece.t).or_default();
                    sums.add_apps(&usage, resources, piece.ms);
                }
            }
            for piece in pieces(sweep.list, tier.step_s) {
                // The processes that nobody saw belong to the moment of the list that missed them.
                if let Some(missed) = procs.missed.value() {
                    let value = Value {
                        column: Column::Missed,
                        value: if piece.is_last { *missed as f32 } else { 0. },
                        weight: 1.,
                    };
                    open.entry(piece.t).or_default().add(&value, piece.ms);
                }
            }
        }

        for piece in pieces(sweep.list, DAY as u32) {
            self.days.add_time(piece.t / DAY, piece.ms, &usage);
        }
        let metered = frame.net.read(|net| net.metered).into_value() == Some(true);
        for piece in pieces(sweep.net, DAY as u32) {
            let day = piece.t / DAY;
            self.days.add_net(day, piece.ms, &usage, metered);
        }
        let today = frame.unix_s.div_euclid(DAY);
        for (group, cpu, io) in self.counters.used(procs) {
            let number = groups.get(&group).copied();
            let own = number.filter(|number| usage.get(number).is_some_and(|app| app.own));
            self.days.add_used(today, own, cpu, io);
        }
    }

    /// Closes every bucket whose end is chosen.
    fn finish(&mut self, is_over: impl Fn(i64) -> bool) {
        for (tier, open) in TIERS.iter().zip(&mut self.open) {
            while let Some(first) = open.first_entry()
                && is_over(*first.key() + i64::from(tier.step_s))
            {
                let (t, sums) = first.remove_entry();
                self.done.extend(sums.part(tier.step_s, t, &self.apps));
            }
        }
    }

    /// The parts that are not finished yet, as they are now: of one tier, or of all.
    pub fn open(&self, step_s: Option<u32>) -> impl Iterator<Item = Part> {
        let tiers = TIERS.iter().zip(&self.open);
        let chosen = tiers.filter(move |(tier, _)| step_s.is_none_or(|one| one == tier.step_s));
        chosen.flat_map(|(tier, open)| {
            let open = open.iter();
            open.filter_map(|(t, sums)| sums.part(tier.step_s, *t, &self.apps))
        })
    }

    /// The second of the last frame.
    pub fn until(&self) -> Option<i64> {
        self.until
    }

    /// The headlines that are new or different since the last call. Each keeps its number.
    pub fn take_verdicts(&mut self) -> BTreeMap<u64, StoredVerdict> {
        self.episodes.take()
    }

    /// The same for the times of recording.
    pub fn take_stretches(&mut self) -> BTreeMap<u64, Stretch> {
        self.stretches.take()
    }

    /// What the apps used on the day that begins at each of these times.
    pub fn days(&self) -> Vec<(i64, AppTotal)> {
        self.days.all(&self.apps)
    }

    /// The same for a file, which adds it to what it has: only whole seconds and KiB, and each of
    /// them once.
    pub fn take_days(&mut self) -> Vec<(i64, AppTotal)> {
        self.days.take(&self.apps)
    }

    /// The user wants nothing to be recorded until the next frame.
    pub fn pause(&mut self) {
        self.stretches.pause();
        self.readings.interrupt();
        self.counters.forget();
        if let Some(until) = self.until {
            self.episodes.end(until);
        }
        self.finish(|_| true);
    }

    /// The user ends the program, so nobody can say what the PC does afterwards.
    pub fn quit(&mut self) {
        self.stretches.quit();
    }

    /// Replaces the list of apps that are recorded only in the sum of all others.
    pub fn leave_out(&mut self, keys: BTreeSet<AppKey>) {
        let is_hidden = |key: &AppKey| keys.contains(key);
        self.episodes.forget(|verdict| {
            let app = verdict.app.as_ref();
            app.is_some_and(|(key, _)| is_hidden(key))
        });
        for part in &mut self.done {
            part.leave_out(is_hidden);
        }
        for number in self.apps.leave_out(keys) {
            for sums in self.open.iter_mut().flat_map(BTreeMap::values_mut) {
                sums.leave_out(number);
            }
            self.days.leave_out(number);
        }
    }

    /// Begins anew. Only the list of the apps that are left out stays.
    pub fn forget_all(&mut self) {
        *self = Self {
            apps: self.apps.forget_all(),
            ..Self::default()
        };
    }

    /// Drops everything that touches this time. What cannot be split is dropped whole.
    pub fn forget(&mut self, range: TimeRange) {
        self.done.retain(|part| !part.touches(range));
        for (tier, open) in TIERS.iter().zip(&mut self.open) {
            open.retain(|t, _| !Part::new(tier.step_s, *t).touches(range));
        }
        // A headline without an end is still there.
        let until = self.until.map_or(i64::MAX, |until| until + 1);
        self.episodes.forget(|verdict| {
            let end = verdict.t_end.unwrap_or(until).max(verdict.t_start + 1);
            verdict.t_start < range.end && end > range.start
        });
        self.days.forget(range);
    }
}

/// For the store with a file.
impl Downsampler {
    /// A time of recording, with the number of [`Began`].
    pub fn stretch(
        time: TimeRange,
        began: i64,
        windows_started: Option<i64>,
        quit: bool,
    ) -> Stretch {
        Stretch {
            start: time.start,
            end: time.end,
            began: Began::from_number(began).unwrap_or(Began::Start),
            windows_started,
            quit,
            missing: Vec::new(),
        }
    }

    /// The times in which the program ran. The stretches come in the order in which they were
    /// recorded.
    pub fn runs(stretches: &[Stretch], range: TimeRange) -> Vec<TimeRange> {
        stretches::runs(stretches, range)
    }

    /// Why there is nothing between them.
    pub fn gaps(stretches: &[Stretch], range: TimeRange) -> Vec<Gap> {
        stretches::gaps(stretches, range)
    }

    /// Whether any part of a headline lies in this time.
    pub fn touches(verdict: &StoredVerdict, range: TimeRange, stretches: &[Stretch]) -> bool {
        episodes::touches(verdict, range, stretches)
    }
}
