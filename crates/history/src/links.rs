//! What the file has of the things that are in memory too.

use crate::rows::Part;
use std::collections::{BTreeMap, HashMap};
use tasklumen_core::history::TimeRange;

#[derive(Debug, Default)]
pub(crate) struct Links {
    /// What the file had of a bucket before it got the first part of what is in memory now. That
    /// part comes again as long as more is added to it, so this is what it is added to.
    bases: HashMap<(u32, i64), Option<Part>>,
    pub(crate) verdicts: Ids,
    pub(crate) sessions: Ids,
}

impl Links {
    /// `None`: the file has nothing of this bucket that is in memory too.
    pub(crate) fn base(&self, step_s: u32, t: i64) -> Option<&Option<Part>> {
        self.bases.get(&(step_s, t))
    }

    /// After new parts are in the file. `is_here` knows whether there is still something in memory
    /// about a bucket.
    pub(crate) fn update(
        &mut self,
        bases: HashMap<(u32, i64), Option<Part>>,
        is_here: impl Fn(&(u32, i64)) -> bool,
    ) {
        self.bases.extend(bases);
        self.bases.retain(|place, _| is_here(place));
    }

    /// Applies a change that the user wants to all buckets, also to these.
    pub(crate) fn change(&mut self, change: impl Fn(&mut Part)) {
        self.bases.values_mut().flatten().for_each(change);
    }

    /// The file does not have these buckets any more.
    pub(crate) fn forget(&mut self, range: TimeRange) {
        self.bases
            .retain(|(step_s, t), _| !Part::new(*step_s, *t).touches(range));
    }
}

/// The ids that things with a number in memory have in the file. An id is never used again, also
/// after its row was deleted.
#[derive(Debug, Default)]
pub(crate) struct Ids {
    known: BTreeMap<u64, i64>,
    next: i64,
}

impl Ids {
    /// Far more than can still change.
    const MOST: usize = 1000;

    /// Gives it an id if it has none.
    pub(crate) fn id(&mut self, number: u64) -> i64 {
        let next = &mut self.next;
        let id = *self.known.entry(number).or_insert_with(|| {
            *next += 1;
            *next
        });
        while self.known.len() > Self::MOST {
            self.known.pop_first();
        }
        id
    }

    pub(crate) fn known(&self, number: u64) -> Option<i64> {
        self.known.get(&number).copied()
    }

    /// The file has ids up to this one.
    pub(crate) fn begin_after(&mut self, highest: i64) {
        self.next = self.next.max(highest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_stays_and_is_never_used_again() {
        let mut ids = Ids::default();
        ids.begin_after(40);
        assert_eq!([ids.id(7), ids.id(8), ids.id(7)], [41, 42, 41]);
        // Another file, in which less is left.
        ids.begin_after(3);
        assert_eq!(
            (ids.id(9), ids.known(8), ids.known(10)),
            (43, Some(42), None)
        );
        for number in 10..5000 {
            ids.id(number);
        }
        assert_eq!((ids.known.len(), ids.known(4999)), (Ids::MOST, Some(5033)));
    }
}
