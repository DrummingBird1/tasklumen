//! Compares two readings of the simulated PC.
//!
//! The real arithmetic is in [`crate::derive`]. This is only as much as the tests of the simulation
//! need, so that they say something about the raw numbers alone.

use crate::{
    model::{
        Column, Consumer, Demand, EngineKind, GpuKind, Mono, Page, PerfView, ProcId, SignalId,
        Speed, Surface,
        raw::{
            RawCpu, RawDiskCounters, RawExtraProc, RawPaging, RawProc, RawProcs, RawTcp, RawTick,
            Reading,
        },
    },
    sim::{
        Scenario,
        play::{Play, Wishes},
        world::World,
    },
};
use std::{collections::HashMap, sync::Arc};

/// 2026-03-12, 14:00 UTC: a time of the day at which people work.
pub(in crate::sim) const START: i64 = 1_773_324_000;

/// What the PC does, calculated from two readings each.
#[derive(Clone, Debug, Default)]
pub(in crate::sim) struct Measured {
    /// Seconds of the story.
    pub(in crate::sim) second: f64,
    /// Shares of all processors.
    pub(in crate::sim) load: f64,
    pub(in crate::sim) spare: f64,
    pub(in crate::sim) interrupts: f64,
    /// Share of the one processor that loses most.
    pub(in crate::sim) interrupts_on_one: f64,
    pub(in crate::sim) processes: HashMap<ProcId, Used>,
    pub(in crate::sim) available: u64,
    /// Share of what can be promised.
    pub(in crate::sim) promised: f64,
    /// Per second.
    pub(in crate::sim) pages: f64,
    pub(in crate::sim) page_reads: f64,
    pub(in crate::sim) disks: Vec<DiskUsed>,
    /// Shares of the connection.
    pub(in crate::sim) received: f64,
    pub(in crate::sim) sent: f64,
    /// Segments per second.
    pub(in crate::sim) segments: f64,
    pub(in crate::sim) sent_again: f64,
    /// Every engine that says how busy it is.
    pub(in crate::sim) engines: Vec<(GpuKind, EngineKind, f64)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::sim) struct Used {
    /// Share of all processors.
    pub(in crate::sim) processor: f64,
    /// Share of one processor.
    pub(in crate::sim) thread: f64,
    /// Bytes per second.
    pub(in crate::sim) disk: f64,
    pub(in crate::sim) io: f64,
    pub(in crate::sim) network: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::sim) struct DiskUsed {
    pub(in crate::sim) active: f64,
    pub(in crate::sim) latency_ms: f64,
    pub(in crate::sim) bytes: f64,
    pub(in crate::sim) transfers: f64,
    /// How long nothing has been finished, in seconds.
    hangs_s: f64,
}

/// Plays a scenario and measures it.
pub(in crate::sim) struct Meter {
    pub(in crate::sim) play: Play,
    begins: Mono,
    /// The newest reading of everything.
    pub(in crate::sim) newest: RawTick,
    pub(in crate::sim) measured: Measured,
    demands: Vec<(Consumer, Demand)>,
}

/// Together they want everything that has a period. Who is signed in and who uses which port is read
/// only for a page of its own.
pub(in crate::sim) fn curious() -> Vec<(Consumer, Demand)> {
    let window = Demand {
        surface: Surface::Visible,
        page: Page::Performance(PerfView::Cpu),
        columns: Column::ALL.iter().copied().collect(),
        ..Demand::none()
    };
    let cli = Demand {
        page: Page::Users,
        signals: SignalId::ALL.iter().copied().collect(),
        ..Demand::none()
    };
    let mcp = Demand {
        page: Page::Ports,
        ..Demand::none()
    };
    vec![
        (Consumer::Window, window),
        (Consumer::Cli, cli),
        (Consumer::Mcp, mcp),
    ]
}

impl Meter {
    pub(in crate::sim) fn new(scenario: &Scenario, seed: u64) -> Self {
        Self::starting(scenario, seed, START)
    }

    pub(in crate::sim) fn starting(scenario: &Scenario, seed: u64, start: i64) -> Self {
        let begins = Mono(scenario.pc.up_s * 1000);
        Self {
            play: Play::new(scenario, seed, start, begins),
            begins,
            newest: RawTick::default(),
            measured: Measured::default(),
            demands: curious(),
        }
    }

    pub(in crate::sim) fn world(&self) -> &World {
        &self.play.world
    }

    /// The window shows these processes now.
    pub(in crate::sim) fn shows(&mut self, rows: &[ProcId]) {
        self.demands[0].1.rows = rows.iter().copied().collect();
        self.play.rows_changed();
    }

    /// The next reading, at this time of the story. `None` if nothing was due.
    pub(in crate::sim) fn read(&mut self, story_ms: u64) -> Option<RawTick> {
        let now = Mono(self.begins.0 + story_ms);
        let wishes = Wishes {
            demands: &self.demands,
            speed: Speed::Normal,
        };
        let tick = self.play.read(now, wishes)?;
        self.compare(&tick);
        self.measured.second = story_ms as f64 / 1000.0;
        self.newest.absorb(tick.clone());
        Some(tick)
    }

    /// Reads once a second up to this one and returns what was measured each time.
    pub(in crate::sim) fn run(&mut self, seconds: u64) -> Vec<Measured> {
        self.read(0);
        self.read(150);
        (1..=seconds)
            .filter_map(|second| {
                self.read(second * 1000)?;
                Some(self.measured.clone())
            })
            .collect()
    }

    fn compare(&mut self, tick: &RawTick) {
        let before = &self.newest;
        let measured = &mut self.measured;
        if let Some((new, old, _)) = both(&tick.cpu, &before.cpu) {
            (
                measured.load,
                measured.interrupts,
                measured.interrupts_on_one,
            ) = processors(new, old);
        }
        if let Some((new, old, seconds)) = both(&tick.procs, &before.procs) {
            let traffic = both(&tick.extra, &before.extra);
            measured.processes = processes(new, old, seconds, self.play.world.pc.logical);
            if let Some((new, old, seconds)) = traffic {
                let sum = |proc: &RawExtraProc| proc.net_rx.unwrap_or(0) + proc.net_tx.unwrap_or(0);
                let old: HashMap<ProcId, u64> =
                    old.procs.iter().map(|proc| (proc.id, sum(proc))).collect();
                for proc in &new.procs {
                    let used = measured.processes.entry(proc.id).or_default();
                    let before = old.get(&proc.id).copied().unwrap_or_default();
                    used.network = (sum(proc) - before) as f64 / seconds;
                }
            }
            measured.spare = new
                .rows
                .iter()
                .filter(|row| row.base_priority < 8)
                .filter_map(|row| measured.processes.get(&row.id))
                .map(|used| used.processor)
                .sum();
        }
        if let Some(Reading { data: Ok(mem), .. }) = &tick.mem {
            measured.available = mem.available;
            let promised = mem.commit.value().zip(mem.commit_limit.value());
            measured.promised = promised.map_or(0.0, |(now, limit)| *now as f64 / *limit as f64);
        }
        if let Some((new, old, seconds)) = both(&tick.mem, &before.mem)
            && let (Some(new), Some(old)) = (new.paging.value(), old.paging.value())
        {
            measured.page_reads = f64::from(new.read_ops - old.read_ops) / seconds;
            let pages =
                |paging: &RawPaging| f64::from(paging.pages_read) + f64::from(paging.pages_written);
            measured.pages = (pages(new) - pages(old)) / seconds;
        }
        measured.disks.resize(
            tick.disks.len().max(measured.disks.len()),
            DiskUsed::default(),
        );
        for (place, (id, new)) in tick.disks.iter().enumerate() {
            let old = before.disks.iter().find(|(other, _)| other == id);
            if let Some((_, old)) = old
                && let (Ok(now), Ok(then)) = (&new.data, &old.data)
            {
                let seconds = new.at.since(old.at).as_secs_f64();
                measured.disks[place] = disk(now, then, seconds, measured.disks[place]);
            }
        }
        if let Some((new, old, seconds)) = both(&tick.nics, &before.nics) {
            let link = self.play.world.pc.link;
            let rate =
                |new: u64, old: u64, link: u64| (new - old) as f64 * 8.0 / seconds / link as f64;
            measured.received = rate(new[0].rx, old[0].rx, link.0);
            measured.sent = rate(new[0].tx, old[0].tx, link.1);
        }
        if let Some((new, old, seconds)) = both(&tick.tcp, &before.tcp) {
            let sent = |tcp: &RawTcp| tcp.v4.sent + tcp.v6.sent;
            let again = |tcp: &RawTcp| f64::from(tcp.v4.resent) + f64::from(tcp.v6.resent);
            measured.segments = (sent(new) - sent(old)) as f64 / seconds;
            measured.sent_again = (again(new) - again(old)) / seconds;
        }
        if let Some((new, old, seconds)) = both(&tick.gpus, &before.gpus) {
            measured.engines.clear();
            for (new, old) in new.iter().zip(old) {
                for (now, then) in new.engines.iter().zip(&old.engines) {
                    if let (Some(now_ran), Some(ran)) = (now.running.value(), then.running.value())
                    {
                        let share = (now_ran.0 - ran.0) as f64 / 1e7 / seconds;
                        measured.engines.push((new.kind, now.kind, share));
                    }
                }
            }
        }
    }
}

/// Two readings of the same source, and the seconds between them.
fn both<'a, T>(
    new: &'a Option<Reading<T>>,
    old: &'a Option<Reading<T>>,
) -> Option<(&'a T, &'a T, f64)> {
    let (new, old) = (new.as_ref()?, old.as_ref()?);
    let seconds = new.at.since(old.at).as_secs_f64();
    Some((new.data.as_ref().ok()?, old.data.as_ref().ok()?, seconds))
}

fn processors(new: &RawCpu, old: &RawCpu) -> (f64, f64, f64) {
    let (mut all, mut idle, mut lost, mut most) = (0, 0, 0, 0.0_f64);
    for (new, old) in new.per_lp.iter().zip(&old.per_lp) {
        let time = (new.kernel.0 + new.user.0) - (old.kernel.0 + old.user.0);
        let interrupts = (new.dpc.0 + new.interrupt.0) - (old.dpc.0 + old.interrupt.0);
        all += time;
        idle += new.idle.0 - old.idle.0;
        lost += interrupts;
        most = most.max(interrupts as f64 / time as f64);
    }
    let share = |part: u64| part as f64 / all as f64;
    (share(all - idle), share(lost), most)
}

fn processes(
    new: &Arc<RawProcs>,
    old: &Arc<RawProcs>,
    seconds: f64,
    logical: u32,
) -> HashMap<ProcId, Used> {
    let old: HashMap<ProcId, _> = old.rows.iter().map(|row| (row.id, row)).collect();
    let used = |row: &RawProc| {
        let before = old.get(&row.id);
        let time = |row: &RawProc| row.user.0 + row.kernel.0;
        let disk = |row: &RawProc| row.disk.value().map_or(0, |disk| disk.read + disk.write);
        let io = |row: &RawProc| row.io.read + row.io.write;
        let since = |now: u64, then: Option<u64>| (now - then.unwrap_or_default()) as f64 / seconds;
        Used {
            processor: since(time(row), before.map(|row| time(row))) / 1e7 / f64::from(logical),
            thread: row
                .busiest_thread
                .map_or(0.0, |time| time.0 as f64 / 1e7 / seconds),
            disk: since(disk(row), before.map(|row| disk(row))),
            io: since(io(row), before.map(|row| io(row))),
            network: 0.0,
        }
    };
    new.rows.iter().map(|row| (row.id, used(row))).collect()
}

fn disk(new: &RawDiskCounters, old: &RawDiskCounters, seconds: f64, last: DiskUsed) -> DiskUsed {
    let clock = (new.query_time.0 - old.query_time.0) as f64;
    let transfers =
        f64::from(new.read_ops - old.read_ops) + f64::from(new.write_ops - old.write_ops);
    let time = (new.read_time.0 - old.read_time.0) + (new.write_time.0 - old.write_time.0);
    let hangs_s = if transfers > 0.0 {
        0.0
    } else {
        last.hangs_s + seconds
    };
    let active = 1.0 - (new.idle_time.0 - old.idle_time.0) as f64 / clock;
    let bytes = (new.bytes.read - old.bytes.read) + (new.bytes.write - old.bytes.write);
    DiskUsed {
        active,
        latency_ms: if transfers > 0.0 {
            time as f64 / 1e4 / transfers
        } else if active > 0.01 {
            hangs_s * 1000.0
        } else {
            0.0
        },
        bytes: bytes as f64 / seconds,
        transfers: transfers / seconds,
        hangs_s,
    }
}
