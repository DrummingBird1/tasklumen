//! Which process uses which engine of a graphics card, and how much of its memory.

use super::super::{
    NOT_YET,
    counters::{Before, combine},
    held::{Held, Moment, Waiting},
};
use crate::model::{
    Cadence, EngineKind, GpuId, GpuMem, GpuUse, Mono, ProcId, ProcRow, Ratio, Row, Sig, Sum,
    raw::{RawGpuProc, RawGpuProcMem, RawTick},
};

#[derive(Debug)]
pub(in crate::derive) struct Engines {
    new_uses: Waiting<Vec<RawGpuProc>>,
    before: Before<Vec<Counter>>,
    /// Sorted by the process, then by the engine.
    uses: Held<Vec<EngineUse>>,
    new_memory: Waiting<Vec<RawGpuProcMem>>,
    /// Sorted by the process.
    memory: Held<Vec<(ProcId, GpuMem)>>,
}

/// One process on one engine.
#[derive(Clone, Copy, Debug)]
struct Counter {
    id: ProcId,
    engine: (GpuId, u32),
    kind: EngineKind,
    running: u64,
    clock: u64,
}

#[derive(Clone, Copy, Debug)]
struct EngineUse {
    id: ProcId,
    engine: (GpuId, u32),
    of_engine: Sig<GpuUse>,
}

impl Engines {
    pub(super) fn new() -> Self {
        Self {
            new_uses: Waiting::default(),
            before: Before::default(),
            uses: Held::new(Row::GpuProcess),
            new_memory: Waiting::default(),
            memory: Held::new(Row::GpuProcessMemory),
        }
    }

    pub(super) fn slept(&mut self) {
        self.new_uses.forget();
        self.before.forget();
    }

    /// `owner` finds the process that had a number at a certain time. `list` is the time of the
    /// list in which it looks.
    pub(super) fn take(
        &mut self,
        raw: &RawTick,
        list: Option<Mono>,
        owner: impl Fn(u32, Mono) -> Option<ProcId>,
    ) {
        if let Some(reading) = self.new_uses.next(&raw.gpu_procs, list) {
            let uses = reading.data.and_then(|rows| {
                let now = counters(&rows, |pid| owner(pid, reading.at));
                let uses = self.before.get().map(|before| compare(&now, before));
                self.before.replace(reading.at, now);
                uses.ok_or(NOT_YET)
            });
            self.uses.keep(reading.at, uses);
        }
        if let Some(reading) = self.new_memory.next(&raw.gpu_proc_mem, list) {
            let memory = reading
                .data
                .map(|rows| memory(&rows, |pid| owner(pid, reading.at)));
            self.memory.keep(reading.at, memory);
        }
    }

    pub(super) fn cadence(&self, moment: Moment<'_>) -> Option<Cadence> {
        self.uses.cadence(moment)
    }

    /// The busiest engine for this process. `first` is when it was first seen.
    pub(super) fn of_process(
        &self,
        moment: Moment<'_>,
        id: ProcId,
        first: Mono,
    ) -> (Sig<GpuUse>, Sig<GpuMem>) {
        let used = self.uses.current(moment).and_then(|uses| {
            let own = uses_of(uses, id);
            if own.is_empty() {
                let nothing = GpuUse {
                    load: Ratio::ZERO,
                    engine: EngineKind::Graphics,
                };
                return or_not_yet(nothing, first, self.uses.at());
            }
            combine(own.iter().map(|own| own.of_engine), NOT_YET, busier)
        });
        let memory = self.memory.current(moment).and_then(|memory| {
            match memory.binary_search_by_key(&id, |(id, _)| *id) {
                Ok(place) => Sig::Value(memory[place].1),
                Err(_) => {
                    let nothing = GpuMem {
                        dedicated: 0,
                        shared: 0,
                    };
                    or_not_yet(nothing, first, self.memory.at())
                }
            }
        });
        (used, memory)
    }

    /// The busiest engine for several processes together. Two of them that use different engines
    /// do not make either of them busier.
    pub(in crate::derive) fn of_group(&self, moment: Moment<'_>, rows: &[&ProcRow]) -> Sum<GpuUse> {
        let alone = Sum::of(rows.iter().map(|row| row.gpu), busier);
        let is_used = |row: &&&ProcRow| row.gpu.value().is_some_and(|used| used.load > Ratio::ZERO);
        let Sig::Value(uses) = self.uses.current(moment) else {
            return alone;
        };
        if rows.iter().filter(is_used).nth(1).is_none() {
            return alone;
        }
        let mut uses: Vec<_> = rows.iter().flat_map(|row| uses_of(uses, row.id)).collect();
        uses.sort_by_key(|used| used.engine);
        let together = uses
            .chunk_by(|one, other| one.engine == other.engine)
            .map(|same| {
                combine(
                    same.iter().map(|used| used.of_engine),
                    NOT_YET,
                    |one, other| {
                        let load = (one.load.get() + other.load.get()).min(1.);
                        GpuUse {
                            load: Ratio::try_from(load).unwrap_or(Ratio::FULL),
                            engine: one.engine,
                        }
                    },
                )
            });
        Sum {
            value: combine(together, NOT_YET, busier),
            partial: alone.partial,
        }
    }
}

/// Of two that are equally busy, the first one.
fn busier(one: GpuUse, other: GpuUse) -> GpuUse {
    if other.load > one.load { other } else { one }
}

/// Windows leaves out a process that uses nothing. That says something only about a process that
/// was there already.
fn or_not_yet<T>(nothing: T, first: Mono, read: Option<Mono>) -> Sig<T> {
    if read.is_some_and(|read| first <= read) {
        Sig::Value(nothing)
    } else {
        Sig::Unavailable(NOT_YET)
    }
}

fn uses_of(uses: &[EngineUse], id: ProcId) -> &[EngineUse] {
    let begin = uses.partition_point(|used| used.id < id);
    let own = uses[begin..].partition_point(|used| used.id == id);
    &uses[begin..begin + own]
}

fn counters(rows: &[RawGpuProc], owner: impl Fn(u32) -> Option<ProcId>) -> Vec<Counter> {
    let counter = |row: &RawGpuProc| {
        Some(Counter {
            id: owner(row.pid)?,
            engine: (row.gpu, row.engine),
            kind: row.kind,
            running: row.running.0,
            clock: row.clock.0,
        })
    };
    let mut counters: Vec<_> = rows.iter().filter_map(counter).collect();
    counters.sort_unstable_by_key(|it| (it.id, it.engine, it.running, it.clock));
    counters.dedup_by(|next, kept| {
        let is_same = (next.id, next.engine) == (kept.id, kept.engine);
        if is_same {
            kept.running = kept.running.saturating_add(next.running);
            kept.clock = kept.clock.max(next.clock);
        }
        is_same
    });
    counters
}

/// Both lists are sorted by the process and the engine.
fn compare(now: &[Counter], before: &[Counter]) -> Vec<EngineUse> {
    let key = |it: &Counter| (it.id, it.engine);
    now.iter()
        .map(|now| {
            let grown = before
                .binary_search_by_key(&key(now), key)
                .ok()
                .and_then(|place| {
                    let before = &before[place];
                    let running = now.running.checked_sub(before.running)?;
                    Some((running, now.clock.checked_sub(before.clock)?))
                });
            let load = Sig::from_option(grown, NOT_YET)
                .and_then(|(running, clock)| Ratio::of(running as f64, clock as f64));
            EngineUse {
                id: now.id,
                engine: now.engine,
                of_engine: load.map(|load| GpuUse {
                    load,
                    engine: now.kind,
                }),
            }
        })
        .collect()
}

/// The memory of each process on all cards together.
fn memory(rows: &[RawGpuProcMem], owner: impl Fn(u32) -> Option<ProcId>) -> Vec<(ProcId, GpuMem)> {
    let of_row = |row: &RawGpuProcMem| {
        let memory = GpuMem {
            dedicated: row.dedicated,
            shared: row.shared,
        };
        Some((owner(row.pid)?, memory))
    };
    let mut memory: Vec<_> = rows.iter().filter_map(of_row).collect();
    memory.sort_by_key(|(id, _)| *id);
    memory.dedup_by(|(id, more), (kept, sum)| {
        let is_same = id == kept;
        if is_same {
            sum.dedicated = sum.dedicated.saturating_add(more.dedicated);
            sum.shared = sum.shared.saturating_add(more.shared);
        }
        is_same
    });
    memory
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pace, Ticks, Timetable, Why, raw::Reading};
    use std::time::Duration;

    const CARD: GpuId = GpuId(1);

    fn id(pid: u32) -> ProcId {
        ProcId {
            pid,
            start: u64::from(pid),
        }
    }

    fn table() -> Timetable {
        let mut table = Timetable::idle(Mono(0));
        for row in [Row::GpuProcess, Row::GpuProcessMemory] {
            table.set(Mono(0), row, Pace::Every(Duration::from_secs(2)));
        }
        table
    }

    /// Reads `(pid, engine, running)` at this second. The engines count in milliseconds here.
    fn read(engines: &mut Engines, second: u64, rows: &[(u32, u32, u64)]) {
        let row = |(pid, engine, running): &(u32, u32, u64)| RawGpuProc {
            pid: *pid,
            gpu: CARD,
            engine: *engine,
            kind: if *engine == 0 {
                EngineKind::Graphics
            } else {
                EngineKind::VideoDecode
            },
            running: Ticks(*running),
            clock: Ticks(second * 1000),
        };
        let at = Mono(second * 1000);
        let reading = Reading {
            at,
            data: Ok(rows.iter().map(row).collect()),
        };
        let raw = RawTick {
            gpu_procs: Some(reading),
            ..Default::default()
        };
        engines.take(&raw, Some(at), |pid, _| (pid != 99).then(|| id(pid)));
    }

    fn load(engines: &Engines, second: u64, pid: u32, first: u64) -> Sig<f32> {
        let table = table();
        let moment = Moment {
            now: Mono(second * 1000),
            filetime: 0,
            table: &table,
        };
        let (used, _) = engines.of_process(moment, id(pid), Mono(first));
        used.map(|used| used.load.percent())
    }

    #[test]
    fn the_busiest_engine_counts_and_no_engine_is_no_load() {
        let mut engines = Engines::new();
        read(&mut engines, 1, &[(8, 0, 0), (8, 1, 0)]);
        assert_eq!(load(&engines, 1, 8, 0), Sig::Unavailable(NOT_YET));
        assert_eq!(load(&engines, 1, 12, 0), Sig::Unavailable(NOT_YET));
        read(&mut engines, 2, &[(16, 0, 900), (8, 1, 500), (8, 0, 250)]);
        assert_eq!(load(&engines, 2, 8, 0), Sig::Value(50.));
        assert_eq!(load(&engines, 2, 12, 0), Sig::Value(0.));
        // Not there at the last reading, or not there yet.
        assert_eq!(load(&engines, 2, 16, 0), Sig::Unavailable(NOT_YET));
        assert_eq!(load(&engines, 2, 12, 2001), Sig::Unavailable(NOT_YET));
        // The driver started again.
        read(&mut engines, 3, &[(8, 1, 400), (8, 0, 260)]);
        assert_eq!(load(&engines, 3, 8, 0), Sig::Value(1.));
        read(&mut engines, 4, &[(8, 0, 9999)]);
        let failed = Sig::Unavailable(Why::SourceFailed);
        assert_eq!(load(&engines, 4, 8, 0), failed);
    }

    #[test]
    fn processes_on_one_engine_add_up_and_on_two_they_do_not() {
        let row = |pid| {
            let mut row = super::super::tests::row(id(pid));
            let used = |percent| GpuUse {
                load: Ratio::try_from(percent).unwrap(),
                engine: EngineKind::Graphics,
            };
            row.gpu = Sig::Value(used(0.5));
            row
        };
        let of = |rows: &[(u32, u32, u64)]| {
            let mut engines = Engines::new();
            let start: Vec<_> = rows
                .iter()
                .map(|(pid, engine, _)| (*pid, *engine, 0))
                .collect();
            read(&mut engines, 1, &start);
            read(&mut engines, 2, rows);
            let table = table();
            let moment = Moment {
                now: Mono(2000),
                filetime: 0,
                table: &table,
            };
            let sum = engines.of_group(moment, &[&row(8), &row(12)]);
            assert!(!sum.partial);
            sum.value.map(|used| (used.load.percent(), used.engine))
        };
        let both = of(&[(8, 1, 500), (12, 1, 250)]);
        assert_eq!(both, Sig::Value((75., EngineKind::VideoDecode)));
        let apart = of(&[(8, 1, 500), (12, 0, 250)]);
        assert_eq!(apart, Sig::Value((50., EngineKind::VideoDecode)));
        let full = of(&[(8, 0, 800), (12, 0, 900)]);
        assert_eq!(full, Sig::Value((100., EngineKind::Graphics)));
    }

    #[test]
    fn memory_on_two_cards_is_one_number() {
        let memory_on = |gpu, pid, dedicated| RawGpuProcMem {
            pid,
            gpu: GpuId(gpu),
            dedicated,
            shared: 1,
        };
        let rows = [
            memory_on(1, 12, 5),
            memory_on(1, 8, 100),
            memory_on(2, 8, 20),
        ];
        let both = |dedicated, shared| GpuMem { dedicated, shared };
        assert_eq!(
            memory(&rows, |pid| Some(id(pid))),
            [(id(8), both(120, 2)), (id(12), both(5, 1))]
        );
    }
}
