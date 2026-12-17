//! Whether the PC is inside the limits in which nothing feels slow.

use super::{
    condition::Test,
    reading::{Disk, Now},
    thresholds::GB,
    track::{Clock, Minute, Track},
};
use crate::model::{DiskId, Mono};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Inside,
    Outside,
    /// The reading is missing.
    Unknown,
}

/// What everybody feels when there is too little of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Resource {
    Processor,
    Disk,
    Memory,
}

#[derive(Clone, Debug)]
pub(super) struct Calm {
    /// In the order in which the first one counts when two are equal.
    watches: [Watch; 3],
    all: Track<Side>,
    last: Mono,
    /// The use of the whole processor, the same without work below normal priority, and the free
    /// memory in bytes.
    pub(super) total: Minute,
    pub(super) load: Minute,
    pub(super) free: Minute,
    /// The last one that was read.
    pub(super) installed: Option<f64>,
    disks: Vec<OneDisk>,
}

#[derive(Clone, Debug)]
struct Watch {
    resource: Resource,
    side: Side,
    track: Track<Side>,
    last: Mono,
    /// The last moment with a reading.
    known: Mono,
}

#[derive(Clone, Debug)]
pub(super) struct OneDisk {
    pub(super) id: DiskId,
    /// Its latency limit in milliseconds.
    pub(super) limit: f64,
    pub(super) active: Minute,
    pub(super) latency: Minute,
    track: Track<Side>,
}

impl Calm {
    /// Longer than every question.
    const KEEP_MS: u64 = 60_000;

    pub(super) fn new(start: Mono) -> Self {
        let watch = |resource| Watch {
            resource,
            side: Side::Unknown,
            track: Track::default(),
            last: start,
            known: start,
        };
        Self {
            watches: [Resource::Processor, Resource::Disk, Resource::Memory].map(watch),
            all: Track::default(),
            last: start,
            total: Minute::default(),
            load: Minute::default(),
            free: Minute::default(),
            installed: None,
            disks: Vec::new(),
        }
    }

    /// `enough_memory`: the rule for low memory sees no sign of it.
    pub(super) fn read(&mut self, now: &Now<'_>, enough_memory: bool) {
        let clock = now.clock;
        self.total.add(clock.now, now.cpu.new, now.cpu.total);
        self.load.add(clock.now, now.cpu.new, now.cpu.load);
        self.free.add(clock.now, now.mem.new, now.mem.available);
        self.installed = now.mem.installed.or(self.installed);
        self.read_disks(now);

        let disks = now.disks.iter().filter(|disk| disk.matters());
        let disks_new = disks.filter_map(|disk| disk.new).min();
        let [processor, disk, memory] = &mut self.watches;
        processor.add(clock, now.cpu.new, of_processor(now));
        disk.add(clock, disks_new, of_disks(now));
        memory.add(clock, now.mem.new, of_memory(now, enough_memory));

        let side = self.side();
        if side == Side::Unknown || now.cpu.new.or(now.mem.new).or(disks_new).is_some() {
            self.all.push(self.last, clock.now, side, Self::KEEP_MS);
            self.last = clock.now;
        }
    }

    fn read_disks(&mut self, now: &Now<'_>) {
        self.disks
            .retain(|one| now.disks.iter().any(|disk| disk.id == one.id));
        for disk in now.disks.iter().filter(|disk| disk.matters()) {
            let place = self.disks.iter().position(|one| one.id == disk.id);
            let place = place.unwrap_or_else(|| {
                self.disks.push(OneDisk {
                    id: disk.id,
                    limit: disk.limit,
                    active: Minute::default(),
                    latency: Minute::default(),
                    track: Track::default(),
                });
                self.disks.len() - 1
            });
            if let (Some(one), Some(from)) = (self.disks.get_mut(place), disk.new) {
                let at = now.clock.now;
                one.limit = disk.limit;
                one.active.add(at, disk.new, disk.active);
                one.latency.add(at, disk.new, disk.latency);
                one.track.push(from, at, of_disk(now, disk), Self::KEEP_MS);
            }
        }
    }

    pub(super) fn of(&self, resource: Resource) -> Side {
        let mut watches = self.watches.iter();
        let watch = watches.find(|watch| watch.resource == resource);
        watch.map_or(Side::Unknown, |watch| watch.side)
    }

    /// All three together, now.
    pub(super) fn side(&self) -> Side {
        let is = |side| self.watches.iter().any(|watch| watch.side == side);
        if is(Side::Outside) {
            Side::Outside
        } else if is(Side::Unknown) {
            Side::Unknown
        } else {
            Side::Inside
        }
    }

    /// For the rules that tell more only if the PC really is busy.
    pub(super) fn is_outside(&self) -> Option<Test> {
        match self.side() {
            Side::Outside => Some(Test::Enter),
            Side::Inside => Some(Test::Exit),
            Side::Unknown => None,
        }
    }

    /// For how many of the last `window` milliseconds all three together were on this side.
    pub(super) fn time(&self, side: Side, clock: Clock, window: u64) -> u64 {
        self.all.time(side, clock.now, window)
    }

    /// When they left the limits for the first time in the last `window` milliseconds.
    pub(super) fn outside_since(&self, clock: Clock, window: u64) -> Option<Mono> {
        self.all.first(Side::Outside, clock.now, window)
    }

    /// For how many milliseconds since then there were readings.
    pub(super) fn measured(&self, clock: Clock, since: Mono) -> u64 {
        let window = clock.since(since);
        window.saturating_sub(self.all.time(Side::Unknown, clock.now, window))
    }

    /// One of the three has had no reading for so long.
    pub(super) fn is_blind(&self, clock: Clock, time: u64) -> bool {
        let mut watches = self.watches.iter();
        watches.any(|watch| clock.since(watch.known) >= time)
    }

    pub(super) fn is_missing_now(&self) -> bool {
        self.watches.iter().any(|watch| watch.side == Side::Unknown)
    }

    /// All three can be read, and none of them was outside in the last `moment` milliseconds.
    pub(super) fn is_settled(&self, clock: Clock, moment: u64) -> bool {
        let outside = |watch: &Watch| watch.track.time(Side::Outside, clock.now, moment);
        let mut watches = self.watches.iter();
        watches.all(|watch| watch.side == Side::Inside && outside(watch) == 0)
    }

    /// The one that was outside its limits for the longest time, also if nobody can read it now.
    pub(super) fn worst(&self, clock: Clock, window: u64) -> Option<Resource> {
        let outside = |watch: &Watch| watch.track.time(Side::Outside, clock.now, window);
        let mut worst = (0, None);
        for watch in &self.watches {
            if outside(watch) > worst.0 {
                worst = (outside(watch), Some(watch.resource));
            }
        }
        worst.1
    }

    /// The disk that was outside its limits for the longest time.
    pub(super) fn worst_disk(&self, clock: Clock, window: u64) -> Option<&OneDisk> {
        let outside = |one: &OneDisk| one.track.time(Side::Outside, clock.now, window);
        let disks = self.disks.iter();
        disks.reduce(|one, other| {
            if outside(other) > outside(one) {
                other
            } else {
                one
            }
        })
    }
}

impl Watch {
    fn add(&mut self, clock: Clock, new: Option<Mono>, side: Side) {
        self.side = side;
        if side == Side::Unknown || new.is_some() {
            self.track.push(self.last, clock.now, side, Calm::KEEP_MS);
            self.last = clock.now;
        }
        if side != Side::Unknown {
            self.known = clock.now;
        }
    }
}

fn side(inside: bool) -> Side {
    if inside { Side::Inside } else { Side::Outside }
}

fn of_processor(now: &Now<'_>) -> Side {
    let load = now.cpu.load;
    load.map_or(Side::Unknown, |load| side(load < now.limits.calm.load))
}

fn of_memory(now: &Now<'_>, enough: bool) -> Side {
    let limits = &now.limits.calm;
    let Some((free, installed)) = now.mem.available.zip(now.mem.installed) else {
        return Side::Unknown;
    };
    side(
        free > limits.available_share * installed
            || free >= limits.available_gb * GB
            || now.paging.map_or(enough, |paging| paging < limits.paging),
    )
}

fn of_disk(now: &Now<'_>, disk: &Disk) -> Side {
    let limits = &now.limits.calm;
    let rests = disk.active.map(|active| active < limits.disk_active);
    let waits = disk.latency;
    let fast = waits.map(|waits| waits < limits.latency_part * disk.limit);
    match (rests, fast) {
        (Some(true), _) | (_, Some(true)) => Side::Inside,
        (Some(false), Some(false)) => Side::Outside,
        _ => Side::Unknown,
    }
}

/// One that answers is enough. The others may have no disk in them, or sleep.
fn of_disks(now: &Now<'_>) -> Side {
    let disks = now.disks.iter().filter(|disk| disk.matters());
    let sides = disks.map(|disk| of_disk(now, disk));
    sides.fold(Side::Unknown, |all, one| match (all, one) {
        (Side::Outside, _) | (_, Side::Outside) => Side::Outside,
        (Side::Inside, _) | (_, Side::Inside) => Side::Inside,
        _ => Side::Unknown,
    })
}
