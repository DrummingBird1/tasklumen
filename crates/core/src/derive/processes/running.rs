//! Who runs at the moment, and whose a bare process number is.

use super::{super::held::Moment, Counters};
use crate::model::{Mono, ProcId, raw::RawProc};
use std::{collections::HashMap, sync::Arc};

/// All processes of the newest list.
#[derive(Debug, Default)]
pub(in crate::derive) struct Running {
    procs: HashMap<ProcId, Kept>,
    /// Sorted, to find a process by its number.
    ids: Vec<ProcId>,
    read: Option<Mono>,
}

/// What stays known about a process from one list to the next.
#[derive(Debug)]
pub(super) struct Kept {
    /// The time of the first list with it.
    pub(super) first: Mono,
    /// The time of the newest list with it.
    last: Mono,
    /// As it was at the start. It can have ended since.
    pub(super) parent: Option<ProcId>,
    pub(super) name: Arc<str>,
    /// `None` until the first list is evaluated.
    pub(super) counters: Option<Counters>,
}

/// What the newest list changed.
#[derive(Debug)]
pub(super) struct Changes {
    pub(super) new: u64,
    pub(super) ended: Vec<ProcId>,
}

impl Running {
    /// When the newest list was read.
    pub(in crate::derive) fn read(&self) -> Option<Mono> {
        self.read
    }

    pub(in crate::derive) fn contains(&self, id: ProcId) -> bool {
        self.procs.contains_key(&id)
    }

    pub(in crate::derive) fn name(&self, id: ProcId) -> Option<&Arc<str>> {
        self.procs.get(&id).map(|kept| &kept.name)
    }

    pub(super) fn get_mut(&mut self, id: ProcId) -> Option<&mut Kept> {
        self.procs.get_mut(&id)
    }

    /// Whose number this was when something else was read. The list has to be younger than that.
    ///
    /// Windows can give the number of an ended process to a new one. A new one is told by its
    /// start, and an old one by the lists that it was in: somebody may have set the clock.
    pub(in crate::derive) fn owner(
        &self,
        pid: u32,
        read: Mono,
        moment: Moment<'_>,
    ) -> Option<ProcId> {
        self.with_number(pid)
            .filter(|id| self.was_there(*id, read, moment))
    }

    /// All processes that ran already when something else was read.
    pub(in crate::derive) fn at(
        &self,
        read: Mono,
        moment: Moment<'_>,
    ) -> impl Iterator<Item = ProcId> {
        self.ids
            .iter()
            .copied()
            .filter(move |id| self.was_there(*id, read, moment))
    }

    fn was_there(&self, id: ProcId, read: Mono, moment: Moment<'_>) -> bool {
        let seen = self.procs.get(&id).is_some_and(|kept| kept.first <= read);
        seen || id.start <= moment.filetime_at(read)
    }

    fn with_number(&self, pid: u32) -> Option<ProcId> {
        let place = self.ids.binary_search_by_key(&pid, |id| id.pid).ok()?;
        Some(self.ids[place])
    }

    /// Takes over a new list. `procs` are sorted, the oldest first.
    pub(super) fn update(&mut self, procs: &[&RawProc], at: Mono) -> Changes {
        self.read = Some(at);
        self.ids.clear();
        self.ids.extend(procs.iter().map(|proc| proc.id));
        self.ids.sort_unstable();
        let mut new = 0;
        for proc in procs {
            if let Some(kept) = self.procs.get_mut(&proc.id) {
                kept.last = at;
                continue;
            }
            new += 1;
            let kept = Kept {
                first: at,
                last: at,
                parent: self.parent_of(proc, at),
                name: proc.name.clone(),
                counters: None,
            };
            self.procs.insert(proc.id, kept);
        }
        let mut ended = Vec::new();
        if self.procs.len() > self.ids.len() {
            self.procs.retain(|id, kept| {
                let runs = kept.last == at;
                if !runs {
                    ended.push(*id);
                }
                runs
            });
            ended.sort_unstable();
        }
        Changes { new, ended }
    }

    /// The parent of a process that is new in this list. Windows only keeps its number, and that
    /// can belong to a younger process by now.
    fn parent_of(&self, proc: &RawProc, at: Mono) -> Option<ProcId> {
        let parent = self.with_number(proc.parent_pid)?;
        let seen_before = self.procs.get(&parent).is_some_and(|kept| kept.first < at);
        (parent != proc.id && (seen_before || parent.start <= proc.id.start)).then_some(parent)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::raw_proc, *};
    use crate::model::Timetable;

    fn list(running: &mut Running, at: u64, procs: &[(u32, u64, u32)]) -> Changes {
        let mut procs: Vec<_> = procs
            .iter()
            .map(|(pid, start, parent_pid)| RawProc {
                parent_pid: *parent_pid,
                ..raw_proc(ProcId {
                    pid: *pid,
                    start: *start,
                })
            })
            .collect();
        procs.sort_by_key(|proc| (proc.id.start, proc.id.pid));
        running.update(&procs.iter().collect::<Vec<_>>(), Mono(at))
    }

    fn parent(running: &mut Running, pid: u32, start: u64) -> Option<u64> {
        let kept = running.get_mut(ProcId { pid, start }).unwrap();
        kept.parent.map(|parent| parent.start)
    }

    #[test]
    fn a_reused_number_makes_no_parent() {
        let mut running = Running::default();
        list(&mut running, 1, &[(4, 0, 0), (8, 100, 4), (12, 90, 8)]);
        assert_eq!(parent(&mut running, 8, 100), Some(0));
        // 8 is younger than 12, so it got the number of the real parent.
        assert_eq!(parent(&mut running, 12, 90), None);
        // A new process cannot become the parent of an old one later.
        let changes = list(
            &mut running,
            2,
            &[(4, 0, 0), (8, 100, 4), (12, 90, 8), (16, 200, 8)],
        );
        assert_eq!((changes.new, changes.ended.len()), (1, 0));
        assert_eq!(parent(&mut running, 16, 200), Some(100));
        assert_eq!(parent(&mut running, 12, 90), None);
    }

    #[test]
    fn somebody_who_sets_the_clock_back_does_not_tear_families_apart() {
        let mut running = Running::default();
        list(&mut running, 1, &[(8, 1000, 0)]);
        list(&mut running, 2, &[(8, 1000, 0), (12, 500, 8)]);
        assert_eq!(parent(&mut running, 12, 500), Some(1000));
    }

    #[test]
    fn a_number_belongs_to_who_had_it_at_that_time() {
        let table = Timetable::idle(Mono(0));
        // At 1000 ms the calendar clock shows 10 000 000 units. A millisecond has 10 000 of them.
        let moment = Moment {
            now: Mono(1000),
            filetime: 10_000_000,
            table: &table,
        };
        let mut running = Running::default();
        list(&mut running, 900, &[(8, 77, 0)]);
        assert!(running.owner(8, Mono(950), moment).is_some());
        assert_eq!(running.owner(12, Mono(950), moment), None);
        // Another process has the number since 980 ms.
        let changes = list(&mut running, 1000, &[(8, 9_800_000, 0)]);
        assert_eq!(changes.ended, [ProcId { pid: 8, start: 77 }]);
        assert_eq!(running.owner(8, Mono(979), moment), None);
        assert!(running.owner(8, Mono(981), moment).is_some());
    }
}
