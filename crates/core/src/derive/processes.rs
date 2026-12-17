//! The rows of the process list.
//!
//! A list is worked on in two steps. First its own numbers are compared with the list before. Then,
//! when the groups are known too, every row gets what the other sources say about its process.

mod engines;
mod running;
mod shares;
mod traffic;

#[cfg(test)]
pub(super) mod tests;

use super::{
    NOT_YET,
    counters::{combine, in_ticks, rate, rates},
    held::{Held, Moment},
    system::CpuTime,
};
use crate::model::{
    Cadence, Eco, GroupId, Identity, IoRate, Mono, NetRate, Pace, ProcClass, ProcCounts, ProcId,
    ProcList, ProcRow, ProcSlow, ProcSnapshot, ProcState, Ratio, Row, RwRate, Sec, ServiceLink,
    Sig, Ticks, Timed, Why,
    raw::{RawProc, RawProcs, RawTick, Reading},
};
use running::Changes;
use shares::Used;
use std::{collections::HashMap, sync::Arc, time::Duration};
use traffic::Traffic;

pub(super) use engines::Engines;
pub(super) use running::Running;

#[derive(Debug)]
pub(super) struct Processes {
    running: Running,
    /// What the next list is compared with. `None` at the start and after sleep.
    before: Option<Sweep>,
    /// The highest number that Windows has given to a process so far.
    last_number: Option<u64>,
    processors: Sig<usize>,
    identities: HashMap<ProcId, Arc<Identity>>,
    columns: HashMap<ProcId, Arc<ProcSlow>>,
    /// Whether the disk counters of this version of Windows are right.
    self_test: Held<bool>,
    traffic: Traffic,
    engines: Engines,
    list: Held<Arc<ProcSnapshot>>,
    totals: Held<Totals>,
    last_start: Sig<Mono>,
}

/// What has to be known about a list when the next one comes.
#[derive(Clone, Copy, Debug)]
struct Sweep {
    at: Mono,
    /// What the calendar clock showed.
    filetime: u64,
    /// What the processors did until then, if that was read together with the list.
    cpu: Sig<CpuTime>,
}

/// The numbers of a process that are compared with the next list.
#[derive(Clone, Copy, Debug)]
struct Counters {
    time: u64,
    cycles: u64,
    ws: u64,
    faults: u32,
    hard_faults: u32,
    /// Bytes read, written and others.
    io: [u64; 3],
    /// Bytes read and written.
    disk: Sig<[u64; 2]>,
}

/// What a row is compared with.
#[derive(Clone, Copy, Debug)]
struct Past {
    counters: Counters,
    wall: Duration,
    /// It was in the list before. Otherwise it began after that, with all counters at 0.
    was_listed: bool,
}

/// All processes of one list together.
#[derive(Clone, Copy, Debug)]
struct Totals {
    idle_prio: Sig<Ratio>,
    compressed: Sig<u64>,
    counts: ProcCounts,
}

/// A new list whose rows do not have everything yet.
#[derive(Debug)]
pub(super) struct Draft {
    pub(super) at: Mono,
    pub(super) list: ProcList,
    /// When each row was first seen.
    first: Vec<Mono>,
    /// At least one process has used a disk. Some versions of Windows leave all of them at 0.
    counts_disks: bool,
}

impl Processes {
    pub(super) fn new() -> Self {
        Self {
            running: Running::default(),
            before: None,
            last_number: None,
            processors: Sig::Unavailable(NOT_YET),
            identities: HashMap::new(),
            columns: HashMap::new(),
            self_test: Held::new(Row::Once),
            traffic: Traffic::new(),
            engines: Engines::new(),
            list: Held::new(Row::Sweep),
            totals: Held::new(Row::Sweep),
            last_start: Sig::Unavailable(NOT_YET),
        }
    }

    pub(super) fn slept(&mut self) {
        self.before = None;
        self.traffic.slept();
        self.engines.slept();
    }

    pub(super) fn running(&self) -> &Running {
        &self.running
    }

    pub(super) fn identities(&self) -> &HashMap<ProcId, Arc<Identity>> {
        &self.identities
    }

    pub(super) fn engines(&self) -> &Engines {
        &self.engines
    }

    pub(super) fn last_start(&self) -> Sig<Mono> {
        self.last_start
    }

    pub(super) fn service(&self) -> ServiceLink {
        self.traffic.link()
    }

    pub(super) fn self_test(&self, moment: Moment<'_>) -> Sig<bool> {
        self.self_test.current(moment).map(|is_right| *is_right)
    }

    pub(super) fn section(&self, moment: Moment<'_>) -> Sec<ProcSnapshot> {
        self.list.section(moment)
    }

    /// What those take that only get what is left over. `part` is the time of the part of the
    /// snapshot in which this stands.
    pub(super) fn idle_prio(&self, moment: Moment<'_>, part: Mono) -> Timed<Ratio> {
        self.totals.timed(moment, part, |totals| totals.idle_prio)
    }

    /// The memory with compressed pages.
    pub(super) fn compressed(&self, moment: Moment<'_>, part: Mono) -> Timed<u64> {
        self.totals.timed(moment, part, |totals| totals.compressed)
    }

    pub(super) fn counts(&self, moment: Moment<'_>, part: Mono) -> Timed<ProcCounts> {
        self.totals
            .timed(moment, part, |totals| Sig::Value(totals.counts))
    }

    /// Gives back the new list, if one came.
    pub(super) fn take(&mut self, raw: &RawTick, moment: Moment<'_>) -> Option<Draft> {
        self.self_test.keep_new(&raw.disk_counters);
        self.traffic.take(raw);
        let cpu = match &raw.cpu {
            Some(Reading { data: Ok(cpu), .. }) => {
                Sig::from_option(CpuTime::of(cpu), Why::SourceFailed)
            }
            Some(Reading { data: Err(why), .. }) => Sig::Unavailable(*why),
            None => Sig::Unavailable(NOT_YET),
        };
        if raw.cpu.is_some() && (cpu.value().is_some() || self.processors.value().is_none()) {
            self.processors = cpu.map(|cpu| cpu.processors);
        }
        let draft = match &raw.procs {
            Some(Reading { at, data: Ok(list) }) if self.running.read() < Some(*at) => {
                let sweep = Sweep {
                    at: *at,
                    filetime: moment.filetime_at(*at),
                    cpu,
                };
                Some(self.compare(list, sweep, moment))
            }
            Some(Reading { at, data: Err(why) }) => {
                self.list.keep(*at, Err(*why));
                self.totals.keep(*at, Err(*why));
                None
            }
            _ => None,
        };
        if draft.is_some() {
            self.identities.retain(|id, _| self.running.contains(*id));
            self.columns.retain(|id, _| self.running.contains(*id));
        }
        // Only now, because they can be about a process that comes with the next list.
        self.identities.extend(raw.identities.iter().cloned());
        self.columns.extend(raw.columns.iter().cloned());
        let running = &self.running;
        let owner = |pid, read| running.owner(pid, read, moment);
        self.engines.take(raw, running.read(), owner);
        draft
    }

    fn compare(&mut self, raw: &RawProcs, now: Sweep, moment: Moment<'_>) -> Draft {
        let mut procs: Vec<&RawProc> = raw.rows.iter().collect();
        // The oldest first: a parent comes before its children, and it does not matter in which
        // order Windows lists them.
        procs.sort_unstable_by_key(|proc| (proc.id.start, proc.id.pid));
        procs.dedup_by_key(|proc| proc.id);
        let Changes { new, ended } = self.running.update(&procs, now.at);
        self.traffic.forget(&ended);
        let before = self.before.replace(now);
        let wall = before.map_or(Duration::ZERO, |before| now.at.since(before.at));
        // If it is the first list, the threads were compared with one that nobody saw here.
        let threads_wall = before
            .and(raw.threads_since)
            .map(|since| now.at.since(since));

        let mut rows = Vec::with_capacity(procs.len());
        let mut used = Vec::with_capacity(procs.len());
        let mut first = Vec::with_capacity(procs.len());
        for proc in &procs {
            let Some(kept) = self.running.get_mut(proc.id) else {
                continue;
            };
            let counters = Counters::of(proc);
            let listed = kept.counters.replace(counters);
            let past = before.and_then(|before| {
                // What began after the list before had used nothing then.
                let is_young = proc.id.start > before.filetime;
                Some(Past {
                    counters: listed.or(is_young.then_some(Counters::START))?,
                    wall,
                    was_listed: listed.is_some(),
                })
            });
            used.push(past.map(|past| Used {
                time: counters.time.checked_sub(past.counters.time),
                cycles: counters.cycles.checked_sub(past.counters.cycles),
            }));
            first.push(kept.first);
            let name = kept.name.clone();
            let parent = kept.parent;
            let parent = parent.filter(|parent| self.running.contains(*parent));
            let thread = busiest_thread(proc.busiest_thread, threads_wall);
            rows.push(row(proc, name, parent, counters, past, thread));
        }

        let busy = now.cpu.and_then(|now| {
            let before = Sig::from_option(before, NOT_YET).and_then(|before| before.cpu);
            before.and_then(|before| now.busy_since(&before))
        });
        let shares = shares::shares(&used, wall, self.processors, busy);
        for (row, share) in rows.iter_mut().zip(shares) {
            row.cpu = share;
        }
        self.totals.keep(now.at, Ok(Totals::of(&rows)));
        if self.last_start.value().is_none() {
            self.last_start = last_start(&rows, now);
        }
        Draft {
            at: now.at,
            first,
            counts_disks: procs.iter().any(|proc| {
                let disk = proc.disk.value();
                disk.is_some_and(|disk| disk.read > 0 || disk.write > 0)
            }),
            list: ProcList {
                rows,
                ended,
                period_ms: moment.period_ms(Row::Sweep).unwrap_or(0),
                missed: self.missed(raw.last_number, new),
                disk: None,
                net: None,
                gpu: None,
            },
        }
    }

    /// Processes that started and ended since the list before. `new` are those that are still
    /// there.
    fn missed(&mut self, last_number: Option<u64>, new: u64) -> Sig<u32> {
        let Some(now) = last_number else {
            return Sig::Unavailable(Why::NotSupported);
        };
        let before = self.last_number;
        // The process with the highest number can have ended.
        self.last_number = before.max(Some(now));
        let started = before.map(|before| now.saturating_sub(before));
        Sig::from_option(started, NOT_YET)
            .map(|started| started.saturating_sub(new).try_into().unwrap_or(u32::MAX))
    }

    /// Adds what the other sources say. `performance` is the speed of the processors compared with
    /// their base speed, and `is_hung` knows the processes with a window that does not react.
    pub(super) fn complete(
        &mut self,
        draft: &mut Draft,
        moment: Moment<'_>,
        performance: Sig<f32>,
        is_hung: impl Fn(ProcId) -> bool,
        group_of: impl Fn(ProcId) -> Option<GroupId>,
    ) {
        if columns_are_over(moment) {
            self.columns.clear();
        }
        let own_disks = self
            .self_test(moment)
            .map(|is_right| is_right && draft.counts_disks);
        let net = self.traffic.net(moment);
        let disk = self.traffic.disk(moment);
        let is_connected = self.traffic.link() == ServiceLink::Connected;
        // Only the rows on the screen have columns, so a row without them does not mean that their
        // source has failed.
        let columns = self.columns.values().map(|slow| slow.at).max();
        let no_columns = moment.table.outdated(Row::Columns, columns, moment.now);
        let no_columns = no_columns.unwrap_or(NOT_YET);
        for (row, first) in draft.list.rows.iter_mut().zip(&draft.first) {
            if let Some(group) = group_of(row.id) {
                row.group = group;
            }
            row.cpu_utility = performance.and_then(|speed| row.cpu.map(|cpu| cpu.get() * speed));
            match own_disks {
                Sig::Value(true) => {}
                Sig::Unavailable(why) if !is_connected => row.disk = Sig::Unavailable(why),
                _ => row.disk = disk.of(row.id, *first).map(rw_rate),
            }
            row.net = net.of(row.id, *first).map(|[rx, tx]| NetRate { rx, tx });
            (row.gpu, row.gpu_mem) = self.engines.of_process(moment, row.id, *first);
            if row.state == ProcState::Running && is_hung(row.id) {
                row.state = ProcState::NotResponding;
            }
            let identity = self.identities.get(&row.id);
            row.critical = match row.class {
                ProcClass::Program => {
                    Sig::from_option(identity, NOT_YET).and_then(|identity| identity.critical)
                }
                _ => Sig::Value(true),
            };
            row.slow = self.columns.get(&row.id).cloned();
            row.eco = eco(row, no_columns, moment);
        }
        draft.list.disk = if own_disks == Sig::Value(true) {
            Some(Cadence {
                at: draft.at,
                period_ms: draft.list.period_ms,
            })
        } else {
            disk.cadence
        };
        draft.list.net = net.cadence;
        draft.list.gpu = self.engines.cadence(moment);
    }

    pub(super) fn publish(&mut self, draft: Draft) {
        self.list.keep(draft.at, Ok(Arc::new(draft.list.into())));
    }
}

impl Counters {
    const START: Self = Self {
        time: 0,
        cycles: 0,
        ws: 0,
        faults: 0,
        hard_faults: 0,
        io: [0; 3],
        disk: Sig::Value([0; 2]),
    };

    fn of(proc: &RawProc) -> Self {
        Self {
            time: proc.user.0.saturating_add(proc.kernel.0),
            cycles: proc.cycles,
            ws: proc.ws,
            faults: proc.faults,
            hard_faults: proc.hard_faults,
            io: [proc.io.read, proc.io.write, proc.io.other],
            disk: proc.disk.map(|disk| [disk.read, disk.write]),
        }
    }
}

/// A row with everything that comes from the list itself, except the share of the processors.
/// `name` is the string that the snapshots before have too.
fn row(
    proc: &RawProc,
    name: Arc<str>,
    parent: Option<ProcId>,
    now: Counters,
    past: Option<Past>,
    max_thread_cpu: Sig<Ratio>,
) -> ProcRow {
    let past = Sig::from_option(past, NOT_YET);
    let listed = past.and_then(|past| {
        let before = past.was_listed.then_some(past.counters);
        Sig::from_option(before, NOT_YET)
    });
    ProcRow {
        id: proc.id,
        parent,
        name,
        class: proc.class,
        session: proc.session,
        group: GroupId(0),
        cpu: Sig::Unavailable(NOT_YET),
        cpu_utility: Sig::Unavailable(NOT_YET),
        cpu_time: Ticks(now.time),
        cycles: proc.cycles,
        max_thread_cpu,
        ws: proc.ws,
        ws_private: proc.ws_private,
        ws_peak: proc.ws_peak,
        ws_delta: listed.and_then(|before| {
            Sig::from_option(proc.ws.checked_signed_diff(before.ws), Why::SourceFailed)
        }),
        commit: proc.commit,
        paged_pool: proc.paged_pool,
        nonpaged_pool: proc.nonpaged_pool,
        faults: proc.faults,
        faults_delta: listed
            .and_then(|before| Sig::from_option(proc.faults.checked_sub(before.faults), NOT_YET)),
        hard_faults: past
            .and_then(|past| rate(proc.hard_faults, past.counters.hard_faults, past.wall)),
        priority: proc.base_priority,
        threads: proc.threads,
        handles: proc.handles,
        io: proc.io,
        io_rate: past
            .and_then(|past| rates(now.io, past.counters.io, past.wall))
            .map(|[read, write, other]| IoRate { read, write, other }),
        disk: now.disk.and_then(|now| {
            let rates = past.and_then(|past| {
                past.counters
                    .disk
                    .and_then(|before| rates(now, before, past.wall))
            });
            rates.map(rw_rate)
        }),
        net: Sig::Unavailable(NOT_YET),
        gpu: Sig::Unavailable(NOT_YET),
        gpu_mem: Sig::Unavailable(NOT_YET),
        state: if proc.suspended {
            ProcState::Suspended
        } else {
            ProcState::Running
        },
        eco: Sig::Unavailable(NOT_YET),
        critical: Sig::Unavailable(NOT_YET),
        job: proc.job,
        slow: None,
    }
}

fn rw_rate([read, write]: [f32; 2]) -> RwRate {
    RwRate { read, write }
}

/// The busiest thread as a share of one processor.
fn busiest_thread(used: Option<Ticks>, wall: Option<Duration>) -> Sig<Ratio> {
    /// Windows counts in steps of up to this long, so a thread that never stops can seem to have
    /// worked a little longer than the time that has passed.
    const STEP: f64 = 156_250.;
    /// Over a shorter time, one step is too much of the whole.
    const SHORTEST: Duration = Duration::from_millis(450);
    let wall = wall.filter(|wall| *wall >= SHORTEST);
    let (Some(Ticks(used)), Some(wall)) = (used, wall) else {
        return Sig::Unavailable(NOT_YET);
    };
    let (used, whole) = (used as f64, in_ticks(wall));
    if used > whole && used <= whole + STEP {
        return Sig::Value(Ratio::FULL);
    }
    Ratio::of(used, whole)
}

impl Totals {
    fn of(rows: &[ProcRow]) -> Self {
        /// The base priority of most programs. What has a lower one only takes what is left over.
        const NORMAL: i8 = 8;
        let low = rows.iter().map(|row| {
            let counts = if row.priority < NORMAL { 1. } else { 0. };
            row.cpu.map(|cpu| f64::from(cpu.get()) * counts)
        });
        let idle_prio = combine(low, NOT_YET, |one, other| one + other);
        let compressed = rows
            .iter()
            .find(|row| row.class == ProcClass::MemoryCompression);
        Self {
            idle_prio: idle_prio.and_then(|sum| Ratio::of(sum.min(1.), 1.)),
            compressed: Sig::from_option(compressed, Why::NotSupported).map(|row| row.ws),
            counts: ProcCounts::of(rows),
        }
    }
}

impl ProcCounts {
    fn of(rows: &[ProcRow]) -> Self {
        let sum = |count: fn(&ProcRow) -> u32| rows.iter().map(count).fold(0, u32::saturating_add);
        Self {
            processes: rows.len().try_into().unwrap_or(u32::MAX),
            threads: sum(|row| row.threads),
            handles: sum(|row| row.handles),
        }
    }
}

/// With "fast startup" the first session, with the services, goes on over a shutdown. Every other
/// session begins anew, so its oldest process tells when that was. `rows` are the oldest first.
fn last_start(rows: &[ProcRow], now: Sweep) -> Sig<Mono> {
    if rows.is_empty() {
        return Sig::Unavailable(NOT_YET);
    }
    let Some(oldest) = rows.iter().find(|row| row.session != 0) else {
        return Sig::Value(Mono(0));
    };
    let age = now.filetime.checked_sub(oldest.id.start);
    Sig::from_option(age, Why::SourceFailed).map(|age| Mono(now.at.0.saturating_sub(age / 10_000)))
}

/// Nobody looks at the columns any more, and the last values are too old to be shown again.
fn columns_are_over(moment: Moment<'_>) -> bool {
    let is_read = matches!(moment.table.pace(Row::Columns), Pace::Every(_));
    let last = Some(moment.now);
    !is_read
        && moment
            .table
            .outdated(Row::Columns, last, moment.now)
            .is_some()
}

/// `missing` is the reason for a row that nobody has looked at lately.
fn eco(row: &ProcRow, missing: Why, moment: Moment<'_>) -> Sig<Eco> {
    const LOWEST_PRIORITY: i8 = 4;
    let is_current = |slow: &&Arc<ProcSlow>| {
        let read = Some(slow.at);
        moment
            .table
            .outdated(Row::Columns, read, moment.now)
            .is_none()
    };
    let slow = Sig::from_option(row.slow.as_ref().filter(is_current), missing);
    let throttled = slow.and_then(|slow| slow.throttled);
    throttled.map(|throttled| match (throttled, row.priority) {
        (false, _) => Eco::Off,
        (true, LOWEST_PRIORITY) => Eco::EfficiencyMode,
        (true, _) => Eco::Throttled,
    })
}
