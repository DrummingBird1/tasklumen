//! What everybody does on average, without playing a single second. The past is made of it, and so
//! is what the counters show when the story begins.

use super::{
    Counter, Lp, Process, TICKS_PER_S, Unit, World,
    devices::{DISK_BURSTS, PAGE},
    memory::CLUSTER,
    work::{BURSTS, SENT},
};
use crate::{
    model::{GpuKind, ProcClass},
    sim::{noise::Noise, pc::GIB},
};

/// Of everything that goes through the network on a usual day, the PC receives this share.
pub(in crate::sim) const RECEIVED: f64 = 1.0 / (1.0 + SENT);

/// What a process uses on a usual day, on average over an hour in which the user is busy.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::sim) struct Average {
    /// Processors.
    pub(in crate::sim) load: f64,
    /// Bytes per second that it reads and writes.
    pub(in crate::sim) disk: f64,
    /// Share of the graphics card.
    pub(in crate::sim) graphics: f64,
    /// Bytes per second that it receives and sends.
    pub(in crate::sim) network: f64,
}

impl World {
    /// One for each of the processes, in the same order.
    pub(in crate::sim) fn averages(&self) -> Vec<Average> {
        let in_turn = self.units.iter().filter(|unit| unit.has_windows()).count();
        let units: Vec<Average> = self
            .units
            .iter()
            .map(|unit| self.average(unit, 1.0 / in_turn.max(1) as f64))
            .collect();
        // The limit for a usual day cuts off the peaks. So the mean is always a little below what
        // everybody wants, and never above the limit.
        let wanted = units.iter().map(|unit| unit.load).sum::<f64>() / self.usual_load_at_most();
        let calm = 1.0 / (1.0 + wanted * wanted).sqrt();
        // Windows itself brings back what is in the page file.
        let paging = self.usual_page_reads() * CLUSTER * PAGE;
        let of = |process: &Process| {
            let unit = units[process.unit];
            let all: f64 = self.of_unit(process.unit).map(|other| other.weight).sum();
            let first = self.of_unit(process.unit).find(|other| other.works);
            let draws = first.is_some_and(|first| first.id == process.id);
            let part = process.weight / all.max(1e-9);
            let is_system = process.class == ProcClass::System;
            Average {
                load: unit.load * calm * part,
                disk: unit.disk * part + if is_system { paging } else { 0.0 },
                graphics: if draws { unit.graphics } else { 0.0 },
                network: unit.network * part,
            }
        };
        self.processes.iter().map(of).collect()
    }

    /// `in_front` is the share of the time in which the user looks at one of the windows.
    fn average(&self, unit: &Unit, in_front: f64) -> Average {
        if unit.gone || unit.sleeps {
            return Average::default();
        }
        let usual = self.pc.everyday * if unit.session > 1 { 0.1 } else { 1.0 };
        let looked_at = if unit.has_windows() { in_front } else { 0.0 };
        let habit = unit.habit;
        let burst = f64::from(habit.burst) * Noise::usual_burst(BURSTS.0, BURSTS.1);
        let disk = Noise::usual_burst(DISK_BURSTS.0, DISK_BURSTS.1) * 4.0;
        let mut cards = self.pc.graphics.iter();
        let card = cards.position(|card| card.kind == GpuKind::Gpu);
        let picture = card.map_or(0.0, |card| self.work_of_a_picture(card));
        Average {
            load: (f64::from(habit.load) + burst) / 1000.0 * usual * (1.0 + 0.6 * looked_at),
            disk: f64::from(habit.disk) * 1024.0 * disk * usual,
            graphics: f64::from(habit.graphics) / 1000.0
                * picture
                * usual
                * (1.0 + 1.5 * looked_at),
            network: f64::from(habit.net) * 1024.0 * (1.0 + SENT) * usual,
        }
    }

    /// What everybody has done since Windows started.
    pub(super) fn look_back(&mut self) {
        let begins = self.first_filetime();
        let up_s = self.begins.0 as f64 / 1000.0;
        let parts: Vec<f64> = (0..self.units.len())
            .map(|unit| self.of_unit(unit).map(|process| process.weight).sum())
            .collect();
        let (mut user, mut kernel, mut read, mut written) = (0, 0, 0, 0);
        let mhz = f64::from(self.pc.mhz);
        for process in &mut self.processes {
            let age_s = if process.id.start == 0 {
                up_s
            } else {
                begins.saturating_sub(process.id.start) as f64 / TICKS_PER_S as f64
            };
            let habit = self.units[process.unit].habit;
            let share = process.weight / parts[process.unit].max(1.0);
            let luck = process.noise.between(2, 0.5, 1.4);
            let processors = (f64::from(habit.load) * 0.8 + f64::from(habit.burst) * 0.04) / 1000.0;
            let ticks = processors * share * luck * age_s * TICKS_PER_S as f64;
            let in_kernel = process.kernel_share();
            process.user = Counter::from((ticks * (1.0 - in_kernel)) as u64);
            process.kernel = Counter::from((ticks * in_kernel) as u64);
            process.cycles = Counter::from((ticks * mhz / 10.0) as u64);
            process.thread = Counter::from((ticks * 0.6) as u64);
            let bytes = f64::from(habit.disk) * 1024.0 * share * luck * age_s;
            process.disk_read = Counter::from((bytes * 0.6) as u64);
            process.disk_written = Counter::from((bytes * 0.4) as u64);
            process.read = Counter::from((bytes * 1.1) as u64 + process.usual / 4);
            process.written = Counter::from((bytes * 0.5) as u64);
            process.reads = Counter::from(process.read.before / 24_000);
            process.writes = Counter::from(process.written.before / 12_000);
            process.others = Counter::from((ticks / 90_000.0) as u64 + 40);
            process.faults = Counter::from(process.usual / 2048 + (ticks / 30_000.0) as u64);
            process.hard_faults = Counter::from(process.usual / 400_000);
            let net = f64::from(habit.net) * 1024.0 * share * luck * age_s;
            process.received = Counter::from(net as u64);
            process.sent = Counter::from((net * SENT) as u64);
            user += process.user.before;
            kernel += process.kernel.before;
            read += process.disk_read.before;
            written += process.disk_written.before;
            self.wire.0.before += process.received.before;
            self.wire.1.before += process.sent.before;
        }
        self.lps = Lp::since_boot(self.pc.logical, self.begins.0 * 10_000, user, kernel);
        let idle: u64 = self.lps.iter().map(|lp| lp.idle.before).sum();
        self.idle_cycles = Counter::from((idle as f64 * mhz / 10.0) as u64);
        // Windows itself has read a lot before anybody signed in.
        for (place, disk) in self.disks.iter_mut().enumerate() {
            let boot = if place == 0 { 3 * GIB } else { GIB / 8 };
            let share = if place == 0 { 1 } else { 0 };
            disk.look_back(read * share + boot, written * share + boot / 3, up_s);
        }
        self.segments.0 = Counter::from(self.wire.1.before / 700 + self.wire.0.before / 2800);
        self.segments.1 = Counter::from(self.segments.0.before / 900);
        for graphics in &mut self.graphics {
            graphics.look_back(up_s);
        }
        self.memory.look_back(up_s);
    }
}
