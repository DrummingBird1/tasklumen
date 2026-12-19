//! The counters of the simulated PC. They only go up, as on a real one.
//!
//! The world goes on in whole seconds. Within a second every counter goes up evenly, so a reading
//! does not depend on how often somebody reads.

mod average;
mod devices;
mod memory;
mod processor;
mod start;
mod work;

pub(super) use average::RECEIVED;
pub(super) use devices::{DiskNow, GraphicsNow, USUAL_TRANSFER};
pub(super) use memory::Memory;
pub(super) use processor::Lp;
pub(super) use start::{OTHER_SESSION, SESSION};
pub(super) use work::day_of;

use super::{
    catalog::{App, Habit},
    noise::Noise,
    pc::{MIB, Pc},
    scenario::{Act, Actor, Doing, Pace, Report, Step},
};
use crate::model::{Media, Mono, PowerMode, ProcClass, ProcId, Refused, SignalId};
use std::{ops::Range, sync::Arc};
use work::{Transfer, Want};

/// 100 ns, as Windows counts.
pub(super) const TICKS_PER_S: u64 = 10_000_000;

/// If nobody looks for longer than this, the PC goes to sleep. So a window that was hidden for hours
/// does not have to work through every second of them.
const SLEEPS_AFTER_S: u64 = 600;

/// From 1601, where Windows begins to count, to 1970.
const SECONDS_TO_1970: i64 = 11_644_473_600;

/// A counter that only goes up.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Counter {
    before: u64,
    step: u64,
}

impl Counter {
    fn from(before: u64) -> Self {
        Self { before, step: 0 }
    }

    /// The next second begins, in which it goes up by `step`.
    fn next(&mut self, step: u64) {
        self.before += self.step;
        self.step = step;
    }

    /// The reading when so many milliseconds of the second have passed.
    pub(super) fn at(self, ms: u64) -> u64 {
        self.before + self.step * ms / 1000
    }

    /// What this second adds.
    pub(super) fn step(self) -> u64 {
        self.step
    }
}

/// Who a process runs as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Account {
    System,
    LocalService,
    NetworkService,
    /// Draws the desktop.
    Session,
    Person,
    OtherPerson,
}

/// What stays the same while a process runs.
#[derive(Clone, Debug)]
pub(super) struct Card {
    pub(super) file: Arc<str>,
    pub(super) path: Option<Arc<str>>,
    pub(super) command_line: Arc<str>,
    pub(super) about: Arc<str>,
    pub(super) publisher: Arc<str>,
    /// The family name and what a person calls it.
    pub(super) package: Option<(Arc<str>, Arc<str>)>,
    pub(super) app_id: Option<Arc<str>>,
    pub(super) account: Account,
    pub(super) elevated: bool,
    pub(super) core: bool,
    pub(super) critical: bool,
    pub(super) protected: bool,
    /// Short names of the services that run in it.
    pub(super) services: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub(super) struct Process {
    pub(super) id: ProcId,
    pub(super) parent: u32,
    pub(super) session: u32,
    pub(super) class: ProcClass,
    pub(super) unit: usize,
    pub(super) card: Arc<Card>,
    /// Its share of the everyday work of its unit, compared with the others.
    weight: f64,
    /// The hard work of a scenario goes to this one.
    works: bool,
    noise: Noise,
    usual_priority: i8,
    /// Only what nobody else wants.
    pub(super) low: bool,
    /// The user turned on efficiency mode.
    pub(super) eco: bool,
    pub(super) suspended: bool,
    /// Private memory on a usual day.
    usual: u64,
    pub(super) private: u64,
    pub(super) shared: u64,
    pub(super) peak: u64,
    pub(super) commit: u64,
    usual_threads: u32,
    usual_handles: u32,
    pub(super) threads: u32,
    pub(super) handles: u32,
    pub(super) user: Counter,
    pub(super) kernel: Counter,
    pub(super) cycles: Counter,
    /// The time of its busiest thread.
    pub(super) thread: Counter,
    pub(super) faults: Counter,
    pub(super) hard_faults: Counter,
    pub(super) reads: Counter,
    pub(super) writes: Counter,
    pub(super) others: Counter,
    pub(super) read: Counter,
    pub(super) written: Counter,
    pub(super) disk_read: Counter,
    pub(super) disk_written: Counter,
    pub(super) received: Counter,
    pub(super) sent: Counter,
    /// For each engine of each graphics card that it uses.
    pub(super) engines: Vec<((usize, usize), Counter)>,
}

impl Process {
    pub(super) fn priority(&self) -> i8 {
        if self.low || self.eco {
            4
        } else {
            self.usual_priority
        }
    }

    fn is_called(&self, name: &str) -> bool {
        *self.card.file == *name || self.card.services.contains(&name)
    }
}

/// An app, or one part of Windows: whatever does something of its own.
#[derive(Clone, Debug)]
pub(super) struct Unit {
    pub(super) name: Arc<str>,
    /// `None` for the parts of Windows.
    pub(super) app: Option<&'static App>,
    habit: Habit,
    noise: Noise,
    /// The second of the story in which it started, if it was not there before.
    started: Option<u64>,
    /// Windows stops it while nobody looks at it.
    sleeps: bool,
    pub(super) session: u32,
    /// It has ended.
    pub(super) gone: bool,
}

/// How the PC is in this second.
#[derive(Clone, Debug, Default)]
pub(super) struct Now {
    pub(super) asleep: bool,
    interrupts: Option<f64>,
    interrupts_on_one: f64,
    pub(super) limit: Option<(f64, u32)>,
    pub(super) saver: bool,
    pub(super) offline: bool,
    pub(super) restart_pending: bool,
    sent_again: Option<f64>,
    paging: Option<f64>,
    /// All apps together fill the memory until only this much is left.
    filled_up_to: Option<u64>,
    pub(super) clock_off_s: i64,
    pub(super) hidden: Vec<SignalId>,
    /// The unit whose window is in front, not counting Tasklumen.
    pub(super) front: Option<usize>,
    pub(super) hung: Vec<usize>,
    pub(super) debugged: Vec<usize>,
    suspended: Vec<usize>,
    paces: Vec<(char, Pace)>,
    pub(super) space: Vec<(char, u64)>,
}

#[derive(Clone, Debug)]
pub(super) struct World {
    pub(super) pc: Pc,
    noise: Noise,
    steps: Vec<Step>,
    /// Seconds since 1970 at the beginning of the story.
    start: i64,
    /// The time of the PC at the beginning of the story.
    begins: Mono,
    second: u64,
    /// When the user signed in, as Windows counts.
    pub(super) signed_in: u64,
    pub(super) units: Vec<Unit>,
    pub(super) processes: Vec<Process>,
    /// How many processes have ever been started.
    pub(super) started: u64,
    last_pid: u32,
    /// Apps that start later, with the second in which they do.
    arrivals: Vec<(u64, &'static App)>,
    pub(super) now: Now,
    pub(super) lps: Vec<Lp>,
    pub(super) idle_cycles: Counter,
    /// How fast the processors run, compared with their usual speed.
    pub(super) pace: f64,
    /// Share of all processors that worked.
    pub(super) load: f64,
    pub(super) memory: Memory,
    pub(super) disks: Vec<DiskNow>,
    /// Received and sent bytes.
    pub(super) wire: (Counter, Counter),
    /// Segments that were sent, and those that were sent again.
    pub(super) segments: (Counter, Counter),
    pub(super) graphics: Vec<GraphicsNow>,
    /// Who fills the memory of the graphics card, if somebody does.
    pub(super) graphics_memory_of: Option<ProcId>,
    /// In degrees Celsius.
    pub(super) heat: f64,
    pub(super) charge: f64,
}

impl World {
    /// `begins` is the time of the PC at which the story begins, and `start` is the same moment in
    /// the calendar.
    pub(super) fn new(pc: Pc, steps: Vec<Step>, seed: u64, start: i64, begins: Mono) -> Self {
        let mut world = Self {
            noise: Noise::new(seed),
            steps,
            start,
            begins,
            second: 0,
            signed_in: 0,
            units: Vec::new(),
            processes: Vec::new(),
            started: 0,
            last_pid: 92,
            arrivals: Vec::new(),
            now: Now::default(),
            lps: Vec::new(),
            idle_cycles: Counter::default(),
            pace: 1.0,
            load: 0.1,
            memory: Memory::default(),
            disks: pc.disks.iter().map(DiskNow::new).collect(),
            wire: Default::default(),
            segments: Default::default(),
            graphics: pc.graphics.iter().map(GraphicsNow::new).collect(),
            graphics_memory_of: None,
            heat: 48.0,
            charge: pc.battery.unwrap_or_default(),
            pc,
        };
        world.start_windows();
        world.start_apps();
        world.look_back();
        world.live();
        world
    }

    /// Lets the PC go on until this second of the story. Returns whether it slept on the way.
    pub(super) fn go_to(&mut self, second: u64) -> bool {
        let left_alone = second.saturating_sub(self.second) > SLEEPS_AFTER_S;
        if left_alone {
            self.stand_still();
            self.second = second - 1;
        }
        let mut slept = left_alone;
        while self.second < second {
            self.second += 1;
            self.live();
            slept |= self.now.asleep;
        }
        slept
    }

    /// The user ends a process.
    pub(super) fn end_process(&mut self, id: ProcId) -> Result<(), Refused> {
        let place = self.processes.iter().position(|process| process.id == id);
        let place = place.ok_or(Refused::Ended)?;
        let process = &self.processes[place];
        if process.card.critical || process.card.protected || Some(id) == self.tasklumen() {
            return Err(Refused::AccessDenied);
        }
        let unit = process.unit;
        let first = self.of_unit(unit).next().map(|process| process.id);
        if first == Some(id) {
            self.end(unit);
        } else {
            self.processes.remove(place);
        }
        Ok(())
    }

    /// The user turns efficiency mode on or off.
    pub(super) fn efficiency(&mut self, id: ProcId, on: bool) -> Result<(), Refused> {
        let process = self.processes.iter_mut().find(|process| process.id == id);
        let process = process.ok_or(Refused::Ended)?;
        if process.card.critical || process.card.protected {
            return Err(Refused::AccessDenied);
        }
        process.eco = on;
        Ok(())
    }

    /// What Windows counts in: 100 ns since 1601. `ms` is the time of the story.
    pub(super) fn filetime(&self, ms: u64) -> u64 {
        self.first_filetime() + ms * 10_000
    }

    fn first_filetime(&self) -> u64 {
        (self.start + SECONDS_TO_1970).max(0) as u64 * TICKS_PER_S
    }

    /// The same on the clock of the PC, which somebody may have changed.
    pub(super) fn clock(&self, ms: u64) -> u64 {
        let off = self.now.clock_off_s * TICKS_PER_S as i64;
        self.filetime(ms).saturating_add_signed(off)
    }

    /// What the calendar clock showed at this second of the story.
    pub(super) fn calendar_at(&self, second: u64) -> i64 {
        let moved = self.steps.iter().filter_map(|step| match step.deed.0 {
            Act::Clock(seconds) if step.seconds.contains(&second) => Some(seconds),
            _ => None,
        });
        self.start + second as i64 + moved.sum::<i64>()
    }

    /// The time of the PC, so many seconds before this second of the story.
    pub(super) fn time_of(&self, second: u64, seconds_ago: u64) -> Mono {
        Mono((self.begins.0 + second * 1000).saturating_sub(seconds_ago * 1000))
    }

    /// Reports of Windows: the second of the story, how long before it they came, and what.
    pub(super) fn reports_in(
        &self,
        seconds: Range<u64>,
    ) -> impl Iterator<Item = (u64, u64, Report)> {
        self.steps.iter().filter_map(move |step| match step.deed.0 {
            Act::Report(report, seconds_ago) if seconds.contains(&step.seconds.start) => {
                Some((step.seconds.start, seconds_ago, report))
            }
            _ => None,
        })
    }

    pub(super) fn second(&self) -> u64 {
        self.second
    }

    pub(super) fn noise(&self) -> Noise {
        self.noise
    }

    /// The process of this program.
    pub(super) fn tasklumen(&self) -> Option<ProcId> {
        let unit = self.unit_of(Actor(super::catalog::TASKLUMEN))?;
        self.of_unit(unit).next().map(|process| process.id)
    }

    pub(super) fn power_mode(&self) -> PowerMode {
        if self.now.saver {
            PowerMode::Saver
        } else {
            PowerMode::Balanced
        }
    }

    fn in_force(&self) -> impl Iterator<Item = Act> {
        self.steps
            .iter()
            .filter(|step| step.seconds.contains(&self.second))
            .map(|step| step.deed.0)
    }

    /// One second.
    fn live(&mut self) {
        self.now = self.how_it_is();
        if self.now.asleep {
            self.stand_still();
            return;
        }
        self.come_and_go();
        // Once more, because somebody who matters may have just started.
        self.now = self.how_it_is();
        let mut wants: Vec<Want> = (0..self.units.len())
            .map(|unit| self.usual_load(unit))
            .collect();
        self.keep_it_usual(&mut wants);
        let mut transfers = self.usual_transfers();
        self.follow_the_scenario(&mut wants, &mut transfers);
        self.suspend();
        self.run_processors(&wants);
        self.fill_memory(&wants);
        self.move_disks(&wants, transfers);
        self.move_packets(&wants);
        self.draw();
        let target = 44.0 + 42.0 * self.load;
        self.heat += (target - self.heat) * 0.04;
        if !self.pc.plugged_in {
            self.charge = (self.charge - 0.000_04).max(0.03);
        }
    }

    fn how_it_is(&self) -> Now {
        let mut now = Now::default();
        for act in self.in_force() {
            match act {
                Act::Does(who, doing) => {
                    let Some(unit) = self.unit_of(who) else {
                        continue;
                    };
                    match doing {
                        Doing::Hangs => now.hung.push(unit),
                        Doing::Debugged => now.debugged.push(unit),
                        Doing::Suspended => now.suspended.push(unit),
                        Doing::InFront => now.front = Some(unit),
                        _ => {}
                    }
                }
                Act::Disk(drive, pace) => now.paces.push((drive, pace)),
                Act::Space(drive, free) => now.space.push((drive, free)),
                Act::Interrupts(share) => now.interrupts = Some(share),
                Act::InterruptsOnOne(share) => now.interrupts_on_one = share,
                Act::Limit(speed, reason) => now.limit = Some((speed, reason)),
                Act::BatterySaver => now.saver = true,
                Act::Offline => now.offline = true,
                Act::RestartPending => now.restart_pending = true,
                Act::SentAgain(share) => now.sent_again = Some(share),
                Act::Paging(pages) => now.paging = Some(pages),
                Act::Filled(left) => now.filled_up_to = Some(left),
                Act::Sleep => now.asleep = true,
                Act::Clock(seconds) => now.clock_off_s += seconds,
                Act::Hidden(signal) => now.hidden.push(signal),
                Act::Report(..) | Act::AnotherPerson => {}
            }
        }
        if now.front.is_none() {
            now.front = self.somebody_in_front();
        }
        now
    }

    /// The user goes from one window to another, but not to one that a scenario is about.
    fn somebody_in_front(&self) -> Option<usize> {
        let open: Vec<usize> = (0..self.units.len())
            .filter(|unit| {
                let unit = &self.units[*unit];
                unit.has_windows() && !self.steps.iter().any(|step| is_about(&step.deed.0, unit))
            })
            .collect();
        // Somebody who reads looks at one window for a minute or two.
        let choice = self.noise.named("front").number(self.second / 90);
        (!open.is_empty()).then(|| open[choice as usize % open.len()])
    }

    pub(super) fn unit_of(&self, who: Actor) -> Option<usize> {
        self.units
            .iter()
            .position(|unit| !unit.gone && *unit.name == *who.0)
            .or_else(|| {
                self.processes
                    .iter()
                    .find(|process| process.is_called(who.0))
                    .map(|process| process.unit)
            })
    }

    fn suspend(&mut self) {
        for process in &mut self.processes {
            let unit = &self.units[process.unit];
            let asleep = unit.sleeps && self.now.front != Some(process.unit);
            process.suspended = asleep || self.now.suspended.contains(&process.unit);
        }
    }

    /// The processes of this unit.
    fn of_unit(&self, unit: usize) -> impl Iterator<Item = &Process> {
        self.processes
            .iter()
            .filter(move |process| process.unit == unit)
    }

    fn windows_lies_on_hard_disk(&self) -> bool {
        self.pc
            .disk_of('C')
            .is_some_and(|disk| self.pc.disks[disk].media != Media::Ssd)
    }

    /// The PC sleeps: nothing is counted.
    fn stand_still(&mut self) {
        for process in &mut self.processes {
            process.counters().for_each(|counter| counter.next(0));
        }
        self.lps.iter_mut().for_each(Lp::stand_still);
        self.idle_cycles.next(0);
        self.memory.stand_still();
        self.disks.iter_mut().for_each(DiskNow::stand_still);
        self.wire.0.next(0);
        self.wire.1.next(0);
        self.segments.0.next(0);
        self.segments.1.next(0);
        self.graphics.iter_mut().for_each(GraphicsNow::stand_still);
    }
}

impl Process {
    fn counters(&mut self) -> impl Iterator<Item = &mut Counter> {
        [
            &mut self.user,
            &mut self.kernel,
            &mut self.cycles,
            &mut self.thread,
            &mut self.faults,
            &mut self.hard_faults,
            &mut self.reads,
            &mut self.writes,
            &mut self.others,
            &mut self.read,
            &mut self.written,
            &mut self.disk_read,
            &mut self.disk_written,
            &mut self.received,
            &mut self.sent,
        ]
        .into_iter()
        .chain(self.engines.iter_mut().map(|(_, counter)| counter))
    }
}

/// Whether a scenario is about this unit.
fn is_about(act: &Act, unit: &Unit) -> bool {
    let Act::Does(who, _) = act else {
        return false;
    };
    *unit.name == *who.0
        || unit
            .app
            .is_some_and(|app| app.parts.iter().any(|part| part.file == who.0))
}

/// Memory for one process, which depends a little on the memory of the PC: programs keep less when
/// there is less.
fn usual_memory(pc: &Pc, mib: u16) -> u64 {
    let gib = (pc.memory >> 30).min(16) as f64;
    (f64::from(mib) * (0.45 + 0.55 * gib / 16.0) * MIB as f64) as u64
}
