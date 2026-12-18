//! The last reading of every source, and when it stops to count.

use super::NOT_YET;
use crate::model::{
    Cadence, Mono, Row, Sec, Sig, Timed, Timetable, Why,
    raw::{New, Reading},
};
use std::sync::Arc;

/// The moment for which a snapshot is made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment<'a> {
    pub(super) now: Mono,
    /// The calendar clock at this moment.
    pub(super) filetime: u64,
    /// How often everything is read.
    pub(super) table: &'a Timetable,
}

impl Moment<'_> {
    /// What the calendar clock showed at another time, if nobody has set it since.
    pub(super) fn filetime_at(&self, at: Mono) -> u64 {
        const PER_MS: u64 = 10_000;
        let later = at.0.saturating_sub(self.now.0).saturating_mul(PER_MS);
        let earlier = self.now.0.saturating_sub(at.0).saturating_mul(PER_MS);
        self.filetime.saturating_add(later).saturating_sub(earlier)
    }

    /// How often this is read at the moment; `None` while nobody reads it regularly.
    pub(super) fn period_ms(&self, row: Row) -> Option<u32> {
        let period = self.table.period(row)?;
        Some(period.as_millis().try_into().unwrap_or(u32::MAX))
    }
}

/// What a source said last. Rates and shares are calculated when the reading comes in, because only
/// then the one before it is known.
#[derive(Debug)]
pub(super) struct Held<T> {
    row: Row,
    last: Option<Reading<T>>,
}

impl<T> Held<T> {
    pub(super) fn new(row: Row) -> Self {
        Self { row, last: None }
    }

    pub(super) fn keep(&mut self, at: Mono, data: Result<T, Why>) {
        self.last = Some(Reading { at, data });
    }

    /// Keeps a reading that needs no calculation, if there is a new one.
    pub(super) fn keep_new(&mut self, new: &New<T>)
    where
        T: Clone,
    {
        if new.is_some() {
            self.last.clone_from(new);
        }
    }

    /// The time of the last reading, also of one that failed.
    pub(super) fn at(&self) -> Option<Mono> {
        self.last.as_ref().map(|last| last.at)
    }

    /// What the source said, however long ago that was.
    pub(super) fn last(&self) -> Option<Result<&T, Why>> {
        self.last
            .as_ref()
            .map(|last| last.data.as_ref().map_err(|why| *why))
    }

    /// What the source said, as long as that counts.
    pub(super) fn current(&self, moment: Moment<'_>) -> Sig<&T> {
        let outdated = moment.table.outdated(self.row, self.at(), moment.now);
        match (outdated, self.last()) {
            (None, Some(data)) => data.into(),
            // A source that has said why it cannot answer is often not asked again. What it said
            // is better than "too old".
            (Some(Why::SourceFailed), Some(Err(why))) if why != NOT_YET => Sig::Unavailable(why),
            (Some(why), _) => Sig::Unavailable(why),
            (None, None) => Sig::Unavailable(NOT_YET),
        }
    }

    /// When it was read and how often it is read; `None` while nobody reads it.
    pub(super) fn cadence(&self, moment: Moment<'_>) -> Option<Cadence> {
        Some(Cadence {
            at: self.at()?,
            period_ms: moment.period_ms(self.row)?,
        })
    }

    /// One value of it, with the time of the reading. If there has not been one, it takes the time
    /// of `part`, in which it stands. With the present time, the part would be a new one in every
    /// snapshot.
    pub(super) fn timed<U>(
        &self,
        moment: Moment<'_>,
        part: Mono,
        value: impl FnOnce(&T) -> Sig<U>,
    ) -> Timed<U> {
        Timed {
            at: self.at().unwrap_or(part),
            val: self.current(moment).and_then(value),
        }
    }
}

impl<T> Held<Arc<T>> {
    /// All of it, as a part of the snapshot.
    pub(super) fn section(&self, moment: Moment<'_>) -> Sec<T> {
        Sec {
            at: self.at().unwrap_or(moment.now),
            data: self.current(moment).map(Arc::clone),
        }
    }
}

impl<T: PartialEq> Held<Arc<T>> {
    /// Like [`Self::keep`]. If nothing has changed, the snapshots go on sharing what they have.
    pub(super) fn share(&mut self, at: Mono, data: Result<T, Why>) {
        let data = data.map(|new| match self.last.take() {
            Some(Reading { data: Ok(old), .. }) if *old == new => old,
            _ => Arc::new(new),
        });
        self.keep(at, data);
    }
}

/// A part that is put together from several sources for every snapshot. As long as nothing in it
/// changes, the snapshots share it.
#[derive(Debug)]
pub(super) struct Shared<T>(Option<Arc<T>>);

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: PartialEq> Shared<T> {
    pub(super) fn section(&mut self, at: Mono, data: Sig<T>) -> Sec<T> {
        let data = data.map(|new| match &self.0 {
            Some(old) if **old == new => old.clone(),
            _ => self.0.insert(Arc::new(new)).clone(),
        });
        Sec { at, data }
    }
}

/// A reading that names processes by their bare numbers. It waits for a list of processes that was
/// read after it, because only such a list says whose numbers they were.
#[derive(Debug)]
pub(super) struct Waiting<T>(Option<Reading<T>>);

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Waiting<T> {
    pub(super) fn forget(&mut self) {
        self.0 = None;
    }
}

impl<T: Clone> Waiting<T> {
    /// The newest reading that can be understood now. `list` is the time of the newest list.
    pub(super) fn next(&mut self, new: &New<T>, list: Option<Mono>) -> Option<Reading<T>> {
        let is_ready = |reading: &mut Reading<T>| {
            reading.data.is_err() || list.is_some_and(|list| reading.at <= list)
        };
        // First the one that waited for this list. Otherwise a source that is always read a little
        // after the list would never have its turn.
        let waited = self.0.take_if(is_ready);
        if new.is_some() {
            self.0.clone_from(new);
        }
        self.0.take_if(is_ready).or(waited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pace;
    use std::time::Duration;

    fn every_second() -> Timetable {
        let mut table = Timetable::idle(Mono(0));
        table.set(Mono(0), Row::Net, Pace::Every(Duration::from_secs(1)));
        table
    }

    fn at(now: u64, table: &Timetable) -> Moment<'_> {
        Moment {
            now: Mono(now),
            filetime: 1_000_000_000,
            table,
        }
    }

    #[test]
    fn a_value_ends_after_three_periods_and_keeps_its_time() {
        let table = every_second();
        let mut held = Held::new(Row::Net);
        assert_eq!(held.current(at(500, &table)), Sig::Unavailable(NOT_YET));
        held.keep(Mono(1000), Ok(7));
        assert_eq!(held.current(at(4000, &table)), Sig::Value(&7));
        let timed =
            |held: &Held<u32>| held.timed(at(4001, &table), Mono(4000), |value| Sig::Value(*value));
        assert_eq!(timed(&held), Timed::missing(Mono(1000), Why::SourceFailed));
        let never = timed(&Held::new(Row::Space));
        assert_eq!(never, Timed::missing(Mono(4000), NOT_YET));
    }

    #[test]
    fn the_reason_of_the_source_outlives_the_three_periods() {
        let table = every_second();
        let mut held: Held<u32> = Held::new(Row::Net);
        for (said, shown) in [
            (Why::NotSupported, Why::NotSupported),
            (NOT_YET, Why::SourceFailed),
        ] {
            held.keep(Mono(1000), Err(said));
            assert_eq!(held.current(at(1000, &table)), Sig::Unavailable(said));
            assert_eq!(held.current(at(9000, &table)), Sig::Unavailable(shown));
        }
        let mut paused = every_second();
        paused.set(Mono(9000), Row::Net, Pace::Paused);
        let why = held.current(at(9000, &paused)).why();
        assert_eq!(why, Some(Why::Paused));
    }

    #[test]
    fn a_part_is_shared_until_something_in_it_changes() {
        let table = every_second();
        let mut held = Held::new(Row::Net);
        let mut shared = Shared::default();
        let mut both = |now, value: Result<u32, Why>| {
            held.share(Mono(now), value);
            let held: Sec<u32> = held.section(at(now, &table));
            let shared = shared.section(Mono(now), value.into());
            assert_eq!(held, shared);
            [held, shared].map(|part| part.data)
        };
        let first = both(1, Ok(7));
        let same = both(2, Ok(7));
        for (first, same) in first.iter().zip(&same) {
            assert!(Arc::ptr_eq(first.value().unwrap(), same.value().unwrap()));
        }
        assert_eq!(both(3, Ok(8))[0], Sig::Value(Arc::new(8)));
        assert_eq!(
            both(4, Err(Why::AccessDenied))[0].why(),
            Some(Why::AccessDenied)
        );
        // Nobody can change what a snapshot already has.
        assert_eq!(first[0], Sig::Value(Arc::new(7)));
    }

    #[test]
    fn a_reading_waits_for_the_next_list_and_is_never_starved() {
        let reading = |at| {
            Some(Reading {
                at: Mono(at),
                data: Ok(at),
            })
        };
        let mut waiting = Waiting::default();
        assert_eq!(waiting.next(&reading(10), Some(Mono(5))), None);
        // Every list is followed by a reading that is a little younger.
        assert_eq!(waiting.next(&reading(20), Some(Mono(15))), reading(10));
        assert_eq!(waiting.next(&reading(30), Some(Mono(25))), reading(20));
        assert_eq!(waiting.next(&None, Some(Mono(30))), reading(30));
        assert_eq!(waiting.next(&None, Some(Mono(40))), None);
        // With both in time, the newer one counts.
        assert_eq!(waiting.next(&reading(50), Some(Mono(45))), None);
        assert_eq!(waiting.next(&reading(60), Some(Mono(60))), reading(60));
        assert_eq!(waiting.next(&None, Some(Mono(70))), None);
    }

    #[test]
    fn the_calendar_clock_is_known_for_other_times_too() {
        let table = every_second();
        let moment = at(5000, &table);
        assert_eq!(moment.filetime_at(Mono(5000)), 1_000_000_000);
        assert_eq!(moment.filetime_at(Mono(4000)), 990_000_000);
        assert_eq!(moment.filetime_at(Mono(5001)), 1_000_010_000);
    }
}
