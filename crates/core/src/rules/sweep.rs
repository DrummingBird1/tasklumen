//! One reading of all processes, added up for each app.

use super::{Frame, attribution::Turn, math::Mean, windows_parts};
use crate::model::{
    Cadence, GroupId, Mono, ProcClass, ProcId, ProcRow, ProcSnapshot, ProcState, Ratio,
    fresh_enough_to_name,
};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};

#[derive(Clone, Debug)]
pub(super) struct Sweep {
    pub(super) at: Mono,
    /// The reading before it, or the start. Every rate in here is the mean of the time since then.
    pub(super) from: Mono,
    pub(super) period: Duration,
    /// In the order of the groups.
    pub(super) uses: Vec<Use>,
    /// All processes together.
    pub(super) all: Amounts,
    /// The part of it that Windows does itself, for example when it writes what it kept in memory.
    /// It does not say for which app.
    pub(super) system: Amounts,
    /// The whole processor.
    pub(super) cpu: Option<f64>,
    /// The same without the work below normal priority.
    pub(super) load: Option<f64>,
    /// Bytes per second that all disks moved, also when no process asked for it.
    pub(super) moved: Option<f64>,
    /// When these were read. They have a rhythm of their own.
    pub(super) disk: Option<Cadence>,
    pub(super) net: Option<Cadence>,
    pub(super) gpu: Option<Cadence>,
    /// Processes that Windows has put to sleep. Their windows cannot answer.
    pub(super) asleep: Vec<ProcId>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Use {
    pub(super) group: GroupId,
    pub(super) amounts: Amounts,
    /// When its first process started, as Windows counts the calendar time.
    pub(super) start: u64,
}

/// `None`: it was read for no process of them.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Amounts {
    /// Of the whole processor.
    pub(super) cpu: Option<f64>,
    /// The same without processes below normal priority.
    pub(super) load: Option<f64>,
    /// Of one logical processor: the busiest thread.
    pub(super) thread: Option<f64>,
    /// Bytes per second that they ask Windows to read and write. Windows may have them in memory.
    pub(super) io: Option<f64>,
    /// Bytes per second that really go to the disks and come from them.
    pub(super) disk: Option<f64>,
    /// Bytes per second.
    pub(super) net: Option<f64>,
    /// Of a graphics card.
    pub(super) gpu: Option<f64>,
    /// Bytes that only they use, without the memory that Windows compressed for other apps.
    pub(super) memory: Option<f64>,
    /// Bytes that Windows promised them.
    pub(super) commit: Option<f64>,
}

impl Amounts {
    /// Of an app that did not run yet.
    const NOTHING: Self = Self {
        cpu: Some(0.),
        load: Some(0.),
        thread: Some(0.),
        io: Some(0.),
        disk: Some(0.),
        net: Some(0.),
        gpu: Some(0.),
        memory: Some(0.),
        commit: Some(0.),
    };

    /// What cannot be read now has no mean. Memory is always that of now.
    fn mean(&self, parts: &[(Self, u64)]) -> Self {
        let of = |what: fn(&Self) -> Option<f64>| {
            what(self)?;
            let mut mean = Mean::default();
            for (amounts, ms) in parts {
                if let Some(value) = what(amounts) {
                    mean.add(value, *ms);
                }
            }
            mean.take().or(what(self))
        };
        Self {
            cpu: of(|it| it.cpu),
            load: of(|it| it.load),
            thread: of(|it| it.thread),
            io: of(|it| it.io),
            disk: of(|it| it.disk),
            net: of(|it| it.net),
            gpu: of(|it| it.gpu),
            memory: self.memory,
            commit: self.commit,
        }
    }

    fn of(row: &ProcRow) -> Self {
        let share = |share: &Ratio| f64::from(share.get());
        Self {
            cpu: row.cpu.value().map(share),
            load: windows_parts::load(row),
            thread: row.max_thread_cpu.value().map(share),
            io: windows_parts::io(row),
            disk: row.disk.value().map(|rate| f64::from(rate.total())),
            net: row.net.value().map(|rate| f64::from(rate.total())),
            gpu: row.gpu.value().map(|using| share(&using.load)),
            memory: (row.class != ProcClass::MemoryCompression).then_some(row.ws_private as f64),
            commit: Some(row.commit as f64),
        }
    }

    fn add(&mut self, other: &Self) {
        let sum = |mine: &mut Option<f64>, other: Option<f64>| {
            *mine = match (*mine, other) {
                (Some(mine), Some(other)) => Some(mine + other),
                (mine, other) => mine.or(other),
            };
        };
        sum(&mut self.cpu, other.cpu);
        sum(&mut self.load, other.load);
        sum(&mut self.io, other.io);
        sum(&mut self.disk, other.disk);
        sum(&mut self.net, other.net);
        sum(&mut self.gpu, other.gpu);
        sum(&mut self.memory, other.memory);
        sum(&mut self.commit, other.commit);
        self.thread = match (self.thread, other.thread) {
            (Some(mine), Some(other)) => Some(mine.max(other)),
            (mine, other) => mine.or(other),
        };
    }
}

/// The newest reading, and the means of the last seconds for what is shown.
#[derive(Clone, Debug, Default)]
pub(super) struct Sweeps {
    last: VecDeque<Sweep>,
    means: Option<Sweep>,
    /// What each app used of the processor, for a longer time.
    processor: VecDeque<Processor>,
}

#[derive(Clone, Debug)]
struct Processor {
    from: Mono,
    at: Mono,
    uses: Vec<(GroupId, f64)>,
}

impl Sweeps {
    /// `window`: the length of these seconds in milliseconds. `long`: the same for
    /// [`Self::most_on_processor`].
    pub(super) fn add(&mut self, sweep: Sweep, window: u64, long: u64) {
        let start = sweep.at.0.saturating_sub(long);
        while self.processor.front().is_some_and(|it| it.at.0 <= start) {
            self.processor.pop_front();
        }
        let uses = sweep.uses.iter();
        let uses = uses.filter_map(|one| Some((one.group, one.amounts.cpu?)));
        self.processor.push_back(Processor {
            from: sweep.from,
            at: sweep.at,
            uses: uses.filter(|(_, cpu)| *cpu > 0.).collect(),
        });
        let start = sweep.at.0.saturating_sub(window);
        self.last.push_back(sweep);
        while self.last.front().is_some_and(|it| it.at.0 <= start) {
            self.last.pop_front();
        }
        self.means = self.last.back().map(|newest| {
            let weight = |one: &Sweep| one.at.0.saturating_sub(one.from.0.max(start));
            let parts = self.last.iter().map(|one| (one, weight(one)));
            newest.mean(&parts.collect::<Vec<_>>())
        });
    }

    /// The app that used most of the processor in the last `window` milliseconds, and how much that
    /// was on average.
    pub(super) fn most_on_processor(&self, now: Mono, window: u64) -> Option<(GroupId, f64)> {
        let start = now.0.saturating_sub(window);
        let mut all = 0;
        let mut sums: BTreeMap<GroupId, f64> = BTreeMap::new();
        for it in &self.processor {
            let ms = it.at.0.saturating_sub(it.from.0.max(start));
            all += ms;
            for (group, cpu) in &it.uses {
                *sums.entry(*group).or_default() += cpu * ms as f64;
            }
        }
        let most = sums
            .into_iter()
            .max_by(|one, other| one.1.total_cmp(&other.1));
        most.filter(|_| all > 0)
            .map(|(group, sum)| (group, sum / all as f64))
    }

    pub(super) fn newest(&self) -> Option<&Sweep> {
        self.last.back()
    }

    pub(super) fn means(&self) -> Option<&Sweep> {
        self.means.as_ref()
    }
}

impl Sweep {
    /// `parts`: the last readings with the milliseconds for which each one counts.
    fn mean(&self, parts: &[(&Self, u64)]) -> Self {
        let uses = self.uses.iter().map(|one| {
            let before = parts.iter().map(|(sweep, ms)| {
                let amounts = sweep.of(one.group).map(|it| it.amounts);
                (amounts.unwrap_or(Amounts::NOTHING), *ms)
            });
            let amounts = one.amounts.mean(&before.collect::<Vec<_>>());
            Use { amounts, ..*one }
        });
        let of = |what: fn(&Self) -> &Amounts| -> Vec<(Amounts, u64)> {
            parts.iter().map(|(one, ms)| (*what(one), *ms)).collect()
        };
        let whole = |what: fn(&Self) -> Option<f64>| {
            let mut mean = Mean::default();
            for (one, ms) in parts {
                if let Some(value) = what(one) {
                    mean.add(value, *ms);
                }
            }
            mean.take()
        };
        Self {
            uses: uses.collect(),
            all: self.all.mean(&of(|one| &one.all)),
            system: self.system.mean(&of(|one| &one.system)),
            cpu: whole(|one| one.cpu),
            load: whole(|one| one.load),
            moved: whole(|one| one.moved),
            asleep: self.asleep.clone(),
            ..*self
        }
    }

    /// `cpu` and `moved`: the means of the whole processor and of all disks since `from`.
    pub(super) fn read(
        frame: &Frame<'_>,
        procs: &ProcSnapshot,
        from: Mono,
        cpu: Option<f64>,
        moved: Option<f64>,
    ) -> Self {
        let mut rows: Vec<&ProcRow> = procs.rows.iter().collect();
        rows.sort_unstable_by_key(|row| (row.group, row.id));
        let mut uses = Vec::new();
        let mut all = Amounts::default();
        let mut system = Amounts::default();
        for rows in rows.chunk_by(|one, other| one.group == other.group) {
            let mut amounts = Amounts::default();
            for row in rows {
                let mine = Amounts::of(row);
                if row.class == ProcClass::System {
                    system.add(&mine);
                }
                amounts.add(&mine);
            }
            all.add(&amounts);
            uses.extend(rows.first().map(|first| Use {
                group: first.group,
                amounts,
                start: rows.iter().map(|row| row.id.start).min().unwrap_or(0),
            }));
        }
        let low = frame
            .cpu
            .get()
            .and_then(|cpu| cpu.idle_prio.val.into_value());
        let low = low.map_or(0., |low| f64::from(low.get()));
        Self {
            at: frame.now,
            from,
            period: Duration::from_millis(procs.period_ms.into()),
            uses,
            all,
            system,
            cpu,
            load: cpu.map(|cpu| (cpu - low).max(0.)),
            moved,
            disk: procs.disk,
            net: procs.net,
            gpu: procs.gpu,
            asleep: rows
                .iter()
                .filter(|row| row.state == ProcState::Suspended)
                .map(|row| row.id)
                .collect(),
        }
    }

    pub(super) fn turn(&self) -> Turn {
        Turn {
            at: self.at,
            from: self.from,
            period: self.period,
        }
    }

    /// It still says something about this moment.
    pub(super) fn is_fresh(&self, now: Mono) -> bool {
        fresh_enough_to_name(now.since(self.at), self.period)
    }

    /// The apps with the most of it, the largest one first.
    pub(super) fn largest(&self, what: fn(&Amounts) -> Option<f64>) -> Vec<(GroupId, f64)> {
        let mut found: Vec<(GroupId, f64)> = self
            .uses
            .iter()
            .filter_map(|one| Some((one.group, what(&one.amounts)?)))
            .collect();
        // A stable order for equal amounts, so that the same frames always give the same app.
        found.sort_by(|one, other| other.1.total_cmp(&one.1).then(one.0.cmp(&other.0)));
        found
    }

    /// The app with the most of it, if it has clearly more than the next one.
    pub(super) fn leader(
        &self,
        what: fn(&Amounts) -> Option<f64>,
        ratio: f64,
    ) -> Option<(GroupId, f64)> {
        let mut first: Option<(GroupId, f64)> = None;
        let mut second = 0_f64;
        for one in &self.uses {
            let Some(amount) = what(&one.amounts) else {
                continue;
            };
            match first {
                Some((_, most)) if amount <= most => second = second.max(amount),
                _ => second = first.replace((one.group, amount)).map_or(0., |it| it.1),
            }
        }
        first.filter(|(_, most)| *most > 0. && *most >= ratio * second)
    }

    pub(super) fn of(&self, group: GroupId) -> Option<&Use> {
        let place = self.uses.binary_search_by_key(&group, |one| one.group);
        self.uses.get(place.ok()?)
    }
}
