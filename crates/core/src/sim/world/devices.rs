//! Disks, the network and the graphics cards.

use super::{Act, Counter, Doing, Process, TICKS_PER_S, Transfer, Unit, Want, World};
use crate::{
    model::{EngineKind, GpuKind, Media, ProcClass},
    sim::{
        hardware::engines,
        pc::{self, GIB, MIB},
        scenario::Pace,
    },
};
use std::collections::BTreeMap;

/// Windows reads from the page file in pages of this size.
pub(super) const PAGE: f64 = 4096.0;

/// What a program reads or writes at once on a usual day.
pub(in crate::sim) const USUAL_TRANSFER: f64 = 24.0 * 1024.0;

/// How often a program needs a disk, as `Noise::burst` takes it.
pub(super) const DISK_BURSTS: (u64, f64) = (12, 0.5);

#[derive(Clone, Debug)]
pub(in crate::sim) struct DiskNow {
    media: Media,
    pub(in crate::sim) read: Counter,
    pub(in crate::sim) written: Counter,
    pub(in crate::sim) reads: Counter,
    pub(in crate::sim) writes: Counter,
    pub(in crate::sim) idle: Counter,
    /// The clock of the disk.
    pub(in crate::sim) clock: Counter,
    read_time: u64,
    write_time: u64,
    /// Ticks for one transfer in this second.
    latency: u64,
    pub(in crate::sim) queue: u32,
    /// In degrees Celsius.
    pub(in crate::sim) heat: f64,
}

impl DiskNow {
    pub(super) fn new(disk: &pc::Disk) -> Self {
        Self {
            media: disk.media,
            read: Counter::default(),
            written: Counter::default(),
            reads: Counter::default(),
            writes: Counter::default(),
            idle: Counter::default(),
            clock: Counter::default(),
            read_time: 0,
            write_time: 0,
            latency: 0,
            queue: 0,
            heat: 36.0,
        }
    }

    pub(super) fn look_back(&mut self, read: u64, written: u64, up_s: f64) {
        let latency = self.usual_latency_ms() * TICKS_PER_S as f64 / 1000.0;
        self.read = Counter::from(read);
        self.written = Counter::from(written);
        self.reads = Counter::from(read / 31_000);
        self.writes = Counter::from(written / 18_000);
        let time = |count: u64| (count as f64 * latency) as u64;
        self.read_time = time(read / 31_000);
        self.write_time = time(written / 18_000);
        let clock = (up_s * TICKS_PER_S as f64) as u64;
        let busy = (self.read_time + self.write_time).min(clock / 2);
        self.clock = Counter::from(clock);
        self.idle = Counter::from(clock - busy);
    }

    pub(in crate::sim) fn usual_latency_ms(&self) -> f64 {
        match self.media {
            Media::Ssd => 0.12,
            Media::Hdd => 8.5,
            Media::Unknown => 3.0,
        }
    }

    /// How many transfers it can do at the same time.
    fn lanes(&self) -> f64 {
        if self.media == Media::Ssd { 8.0 } else { 1.0 }
    }

    /// Windows adds the time of a transfer when it is done. So the time always fits the number of
    /// transfers, in the middle of a second too.
    pub(in crate::sim) fn read_time(&self, ms: u64) -> u64 {
        self.read_time + (self.reads.at(ms) - self.reads.at(0)) * self.latency
    }

    pub(in crate::sim) fn write_time(&self, ms: u64) -> u64 {
        self.write_time + (self.writes.at(ms) - self.writes.at(0)) * self.latency
    }

    fn next(&mut self, sum: &Done, latency: u64, active: f64) {
        self.read_time += self.reads.step() * self.latency;
        self.write_time += self.writes.step() * self.latency;
        self.latency = latency;
        self.read.next(sum.bytes_read);
        self.written.next(sum.bytes_written);
        // Whoever moves a byte needs a whole transfer for it.
        self.reads.next(sum.reads.ceil() as u64);
        self.writes.next(sum.writes.ceil() as u64);
        let busy = (active.clamp(0.0, 1.0) * TICKS_PER_S as f64) as u64;
        self.idle.next(TICKS_PER_S - busy);
        self.clock.next(TICKS_PER_S);
        let target = 33.0 + 15.0 * active;
        self.heat += (target - self.heat) * 0.01;
    }

    pub(super) fn stand_still(&mut self) {
        self.next(&Done::default(), 0, 1.0);
        self.idle.next(0);
        self.clock.next(0);
        self.queue = 0;
    }
}

#[derive(Clone, Debug)]
pub(in crate::sim) struct GraphicsNow {
    pub(in crate::sim) engines: Vec<EngineNow>,
    /// Memory of its own that is in use.
    pub(in crate::sim) dedicated: u64,
    pub(in crate::sim) shared: u64,
    /// Share of the time that its busiest engine works.
    pub(in crate::sim) load: f64,
    pub(in crate::sim) heat: f64,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::sim) struct EngineNow {
    pub(in crate::sim) kind: EngineKind,
    pub(in crate::sim) running: Counter,
}

impl GraphicsNow {
    pub(super) fn new(card: &pc::Graphics) -> Self {
        let engine = |kind: &EngineKind| EngineNow {
            kind: *kind,
            running: Counter::default(),
        };
        Self {
            engines: engines(card.kind).iter().map(engine).collect(),
            dedicated: 0,
            shared: 0,
            load: 0.0,
            heat: 41.0,
        }
    }

    pub(super) fn look_back(&mut self, up_s: f64) {
        for (place, engine) in self.engines.iter_mut().enumerate() {
            let share = 0.04 / (place * place + 1) as f64;
            engine.running = Counter::from((up_s * share * TICKS_PER_S as f64) as u64);
        }
    }

    pub(super) fn stand_still(&mut self) {
        self.engines
            .iter_mut()
            .for_each(|engine| engine.running.next(0));
    }
}

/// What one process moves in a second: bytes to and from disks, and all that it reads and writes.
#[derive(Clone, Copy, Default)]
struct Moved {
    disk_read: u64,
    disk_written: u64,
    read: f64,
    written: f64,
    transfers: (f64, f64),
}

/// What a disk does in a second.
#[derive(Default)]
struct Done {
    bytes_read: u64,
    bytes_written: u64,
    /// How many transfers.
    reads: f64,
    writes: f64,
    /// Share of the second that it worked.
    busy: f64,
}

impl Transfer {
    /// The bytes that are moved at once. Somebody who copies a lot moves big pieces.
    fn size(&self) -> f64 {
        match self.read + self.write {
            _ if !self.meant => USUAL_TRANSFER,
            much if much > 50.0 * MIB as f64 => MIB as f64,
            _ => 64.0 * 1024.0,
        }
    }
}

impl World {
    /// What everybody reads and writes on a usual day.
    pub(super) fn usual_transfers(&self) -> Vec<Transfer> {
        let mut transfers = Vec::new();
        let hard_disk = self.windows_lies_on_hard_disk();
        for (place, unit) in self.units.iter().enumerate().filter(|(_, unit)| !unit.gone) {
            let noise = unit.noise.named("disk");
            let mood = noise.burst(self.second, DISK_BURSTS.0, DISK_BURSTS.1) * 4.0;
            let usual = f64::from(unit.habit.disk) * 1024.0 * mood * self.busy(unit);
            // A program that starts is read from the disk first.
            let start = self.start_work(unit) * if hard_disk { 7.0 } else { 45.0 };
            let read = usual * 0.6 + start * MIB as f64;
            if read > 0.0 && !self.asleep(place, unit) {
                transfers.push(Transfer {
                    unit: place,
                    disk: 0,
                    read,
                    write: usual * 0.4,
                    meant: false,
                });
            }
        }
        transfers
    }

    fn asleep(&self, place: usize, unit: &Unit) -> bool {
        unit.sleeps && self.now.front != Some(place)
    }

    pub(super) fn move_disks(&mut self, wants: &[Want], transfers: Vec<Transfer>) {
        let mut moved = vec![Moved::default(); self.processes.len()];
        for place in 0..self.disks.len() {
            let here = transfers.iter().filter(|transfer| transfer.disk == place);
            let here: Vec<Transfer> = here.copied().collect();
            self.move_disk(place, &here, &mut moved);
        }
        for (process, moved) in self.processes.iter_mut().zip(moved) {
            let want = wants[process.unit];
            let cached = if process.works { want.cached } else { 0.0 };
            let ticks = (process.user.step() + process.kernel.step()) as f64;
            process.disk_read.next(moved.disk_read);
            process.disk_written.next(moved.disk_written);
            // Programs also read what is still in memory.
            let small = ticks / 900.0;
            process.read.next((moved.read + cached + small) as u64);
            process.written.next((moved.written + small / 4.0) as u64);
            process
                .reads
                .next((moved.transfers.0 + cached / 65_536.0 + small / 4_000.0) as u64);
            process
                .writes
                .next((moved.transfers.1 + small / 9_000.0) as u64);
            process.others.next((ticks / 60_000.0) as u64);
        }
    }

    fn move_disk(&mut self, place: usize, transfers: &[Transfer], moved: &mut [Moved]) {
        let disk = &self.disks[place];
        let pace = self.pace_of(place);
        let noise = self.noise.named("disk").of(place as u64);
        let base_ms = disk.usual_latency_ms() * (0.8 + 0.5 * noise.drift(self.second, 5));
        let lanes = disk.lanes();

        // The seconds that the disk needs for it. Small things come one after the other.
        let time = |transfer: &Transfer| {
            let count = (transfer.read + transfer.write) / transfer.size();
            count * base_ms / 1000.0 / if transfer.meant { lanes } else { 1.0 }
        };
        let work = |meant: bool| -> f64 {
            let here = transfers.iter().filter(|transfer| transfer.meant == meant);
            here.map(time).sum()
        };
        let (usual, meant) = (work(false), work(true));
        // On a usual day a disk has time left. It has none while many programs start.
        let starting = self
            .units
            .iter()
            .filter(|unit| self.start_work(unit) > 0.0)
            .count();
        let most = if starting >= 3 { 12.0 } else { 0.22 };
        let usual_part = (most / usual.max(1e-9)).min(1.0);
        // Whoever comes when the disk has no time left has to wait.
        let late = (usual * usual_part + meant).max(1.0);
        let part = if pace.is_some() { 1.0 } else { 1.0 / late };

        let nothing_is_done = match pace {
            Some(Pace::Stuck) => true,
            Some(Pace::Every(seconds)) => self.second % seconds != seconds - 1,
            _ => false,
        };
        let mut sum = Done::default();
        if !matches!(pace, Some(Pace::Stuck | Pace::Every(_))) {
            for transfer in transfers {
                let part = part * if transfer.meant { 1.0 } else { usual_part };
                sum.busy += time(transfer) * part;
                self.hand_out(transfer, part, moved, &mut sum);
            }
            if place == 0 {
                self.move_pages(moved, &mut sum);
                sum.busy += (self.memory.page_reads.step() as f64) * base_ms / 1000.0 / lanes;
            }
        }

        let (active, ms) = match pace {
            Some(Pace::Busy(share, ms)) => {
                // Small things that nobody in particular wants fill the time that it is busy.
                let small = (share * 1000.0 / ms - sum.reads - sum.writes).max(0.0);
                sum.reads += small;
                sum.bytes_read += (small * PAGE) as u64;
                (
                    share,
                    ms * (0.98 + 0.04 * noise.of(1).drift(self.second, 3)),
                )
            }
            Some(Pace::Stuck) => (1.0, 0.0),
            Some(Pace::Every(seconds)) => {
                if !nothing_is_done {
                    sum.reads = 1.0;
                    sum.bytes_read = PAGE as u64;
                }
                (1.0, seconds as f64 * 1000.0)
            }
            None => (sum.busy.min(1.0), base_ms * late.min(14.0)),
        };
        let latency = (ms * TICKS_PER_S as f64 / 1000.0) as u64;
        let waiting = (sum.reads + sum.writes) * ms / 1000.0;
        let disk = &mut self.disks[place];
        disk.next(&sum, latency, active);
        disk.queue = match pace {
            Some(Pace::Stuck | Pace::Every(_)) => 3,
            _ => (waiting + 0.5) as u32,
        };
    }

    /// What a scenario says about the disk.
    fn pace_of(&self, place: usize) -> Option<Pace> {
        let drives = &self.pc.disks[place].drives;
        let here = |letter: char| drives.iter().any(|drive| drive.letter == letter);
        let mut told = self.now.paces.iter().rev();
        told.find(|(letter, _)| here(*letter))
            .map(|(_, pace)| *pace)
    }

    /// Gives every process of the unit its part of the transfer.
    fn hand_out(&self, transfer: &Transfer, part: f64, moved: &mut [Moved], sum: &mut Done) {
        let weight = |process: &Process| match transfer.meant {
            _ if process.unit != transfer.unit => 0.0,
            true => f64::from(u8::from(process.works)),
            false => process.weight,
        };
        let all: f64 = self.processes.iter().map(weight).sum();
        for (process, moved) in self.processes.iter().zip(moved.iter_mut()) {
            let own = weight(process) / all.max(1e-9) * part;
            if own == 0.0 {
                continue;
            }
            let (read, write) = (transfer.read * own, transfer.write * own);
            moved.disk_read += read as u64;
            moved.disk_written += write as u64;
            moved.read += read;
            moved.written += write;
            moved.transfers.0 += read / transfer.size();
            moved.transfers.1 += write / transfer.size();
            sum.bytes_read += read as u64;
            sum.bytes_written += write as u64;
            sum.reads += read / transfer.size();
            sum.writes += write / transfer.size();
        }
    }

    /// The page file lies on the disk of Windows, and Windows itself moves the pages.
    fn move_pages(&self, moved: &mut [Moved], sum: &mut Done) {
        let is_system = |process: &Process| process.class == ProcClass::System;
        let Some(system) = self.processes.iter().position(is_system) else {
            return;
        };
        let read = self.memory.pages_read.step() * PAGE as u64;
        let written = self.memory.pages_written.step() * PAGE as u64;
        moved[system].disk_read += read;
        moved[system].disk_written += written;
        sum.bytes_read += read;
        sum.bytes_written += written;
        sum.reads += self.memory.page_reads.step() as f64;
        sum.writes += written as f64 / (64.0 * 1024.0);
    }

    pub(super) fn move_packets(&mut self, wants: &[Want]) {
        let connected = if self.now.offline { 0.0 } else { 1.0 };
        let most = (self.pc.link.0 as f64 / 8.0, self.pc.link.1 as f64 / 8.0);
        let usual: (f64, f64) = wants.iter().fold((0.0, 0.0), |sum, want| {
            (sum.0 + want.received, sum.1 + want.sent)
        });
        // On a usual day nobody notices the network.
        let part = |most: f64, usual: f64| (most * 0.2 / usual.max(1.0)).min(1.0) * connected;
        let part = (part(most.0, usual.0), part(most.1, usual.1));
        let mut wire = (0, 0);
        let mut own = Vec::with_capacity(self.processes.len());
        for process in &self.processes {
            let want = wants[process.unit];
            let weight = |all: f64, mine: f64| if all > 0.0 { mine / all } else { 0.0 };
            let (mut all, mut workers) = (0.0, 0.0);
            for other in self.of_unit(process.unit) {
                all += other.weight;
                workers += f64::from(u8::from(other.works));
            }
            let (usual, hard) = (
                weight(all, process.weight),
                weight(workers, f64::from(u8::from(process.works))) * connected,
            );
            let received = want.received * part.0 * usual + want.receives * most.0 * hard;
            let sent = want.sent * part.1 * usual + want.sends * most.1 * hard;
            let (received, sent) = (received as u64, sent as u64);
            wire.0 += received;
            wire.1 += sent;
            let inside = (want.loopback * hard) as u64;
            own.push((
                received + inside,
                sent + inside,
                want.carries && process.works,
            ));
        }
        for (process, (received, sent, carries)) in self.processes.iter_mut().zip(own) {
            // Everything goes through it once more, but not through the cable.
            let more = if carries { wire } else { (0, 0) };
            process.received.next(received + more.0);
            process.sent.next(sent + more.1);
        }
        self.wire.0.next(wire.0);
        self.wire.1.next(wire.1);
        let segments = wire.1 / 1300 + wire.0 / 2800;
        let segments = if self.now.offline { 0 } else { segments + 2 };
        let again = self.now.sent_again.unwrap_or(0.0006);
        self.segments.0.next(segments);
        self.segments
            .1
            .next((segments as f64 * again + 0.001) as u64);
    }

    pub(super) fn draw(&mut self) {
        let second = self.second;
        // Who uses which engine of which card, and for how much of the second.
        let mut shares: BTreeMap<(usize, usize, usize), f64> = BTreeMap::new();
        let card_of = |kind: GpuKind| self.pc.graphics.iter().position(|card| card.kind == kind);
        let engine_of = |card: usize, kind: EngineKind| {
            let engines = &self.graphics[card].engines;
            engines.iter().position(|engine| engine.kind == kind)
        };
        let worker = |unit: usize| {
            let works = |process: &Process| process.unit == unit && process.works;
            self.processes.iter().position(works)
        };
        if let Some(card) = card_of(GpuKind::Gpu) {
            let power = self.work_of_a_picture(card);
            for (place, unit) in self.units.iter().enumerate().filter(|(_, unit)| !unit.gone) {
                if unit.habit.graphics == 0 || self.asleep(place, unit) || unit.session > 1 {
                    continue;
                }
                let Some(process) = worker(place) else {
                    continue;
                };
                let mood = 0.4 + 1.2 * unit.noise.named("graphics").drift(second, 6);
                let front = if self.now.front == Some(place) {
                    2.5
                } else {
                    1.0
                };
                let share = f64::from(unit.habit.graphics) / 1000.0 * mood * front;
                shares.insert(
                    (process, card, 0),
                    (share * power * self.pc.everyday).min(0.2),
                );
            }
        }
        let mut free_memory = None;
        for step in self
            .steps
            .iter()
            .filter(|step| step.seconds.contains(&second))
        {
            let Act::Does(who, doing) = step.deed.0 else {
                continue;
            };
            let process = self.unit_of(who).and_then(worker);
            match doing {
                Doing::Graphics { on, engine, share } => {
                    let place = card_of(on).and_then(|card| Some((card, engine_of(card, engine)?)));
                    if let (Some(process), Some((card, engine))) = (process, place) {
                        let wobble = 0.995 + 0.005 * self.noise.named("frames").drift(second, 3);
                        *shares.entry((process, card, engine)).or_default() += share * wobble;
                    }
                }
                Doing::GraphicsMemoryFree(left) => free_memory = process.map(|who| (who, left)),
                _ => {}
            }
        }
        self.run_engines(shares);
        self.fill_graphics_memory(free_memory);
    }

    /// The same picture is less work for a card with memory of its own.
    pub(super) fn work_of_a_picture(&self, card: usize) -> f64 {
        if self.pc.graphics[card].dedicated > 0 {
            0.35
        } else {
            0.8
        }
    }

    fn run_engines(&mut self, mut shares: BTreeMap<(usize, usize, usize), f64>) {
        // Nobody gets more than the time that there is.
        let mut sums: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for ((_, card, engine), share) in &shares {
            *sums.entry((*card, *engine)).or_default() += share;
        }
        for ((_, card, engine), share) in &mut shares {
            *share /= sums[&(*card, *engine)].max(1.0);
        }
        let mut used: BTreeMap<(usize, usize), u64> = BTreeMap::new();
        for (place, process) in self.processes.iter_mut().enumerate() {
            for (engine, counter) in &mut process.engines {
                let share = shares
                    .remove(&(place, engine.0, engine.1))
                    .unwrap_or_default();
                let ticks = (share * TICKS_PER_S as f64) as u64;
                counter.next(ticks);
                *used.entry(*engine).or_default() += ticks;
            }
        }
        for ((place, card, engine), share) in shares {
            let ticks = (share * TICKS_PER_S as f64) as u64;
            let mut counter = Counter::default();
            counter.next(ticks);
            self.processes[place]
                .engines
                .push(((card, engine), counter));
            *used.entry((card, engine)).or_default() += ticks;
        }
        for (card, graphics) in self.graphics.iter_mut().enumerate() {
            let mut most = 0;
            for (place, engine) in graphics.engines.iter_mut().enumerate() {
                let ticks = used.get(&(card, place)).copied().unwrap_or_default();
                engine.running.next(ticks);
                most = most.max(ticks);
            }
            graphics.load = most as f64 / TICKS_PER_S as f64;
            let target = 39.0 + 38.0 * graphics.load;
            graphics.heat += (target - graphics.heat) * 0.05;
        }
    }

    fn fill_graphics_memory(&mut self, somebody: Option<(usize, u64)>) {
        for (card, graphics) in self.graphics.iter_mut().enumerate() {
            let users = self
                .processes
                .iter()
                .filter(|process| process.engines.iter().any(|(engine, _)| engine.0 == card))
                .count() as u64;
            let mood = self.noise.named("graphics memory").of(card as u64);
            let mood = 0.9 + 0.2 * mood.drift(self.second, 80);
            let usual = ((170 * MIB + users * 60 * MIB) as f64 * mood) as u64;
            let total = self.pc.graphics[card].dedicated;
            graphics.dedicated = if total == 0 { 0 } else { usual.min(total / 2) };
            graphics.shared = if total == 0 { usual } else { usual / 5 };
        }
        // The card with memory of its own, if there is one.
        let own = self
            .pc
            .graphics
            .iter()
            .position(|card| card.dedicated >= GIB);
        if let (Some(card), Some((_, left))) = (own, somebody) {
            self.graphics[card].dedicated = self.pc.graphics[card].dedicated.saturating_sub(left);
        }
        self.graphics_memory_of = somebody.map(|(place, _)| self.processes[place].id);
    }
}
