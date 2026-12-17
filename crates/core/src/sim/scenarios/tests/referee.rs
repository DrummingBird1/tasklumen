//! Watches a scenario and notes, second by second, for which sentences the raw values speak.
//!
//! The limits are written down here once more on purpose: so the scenarios and the rules check each
//! other.

mod now;

use crate::{
    model::{ProcId, SysEvent},
    rules::VariantId as V,
    sim::{
        Scenario,
        pc::{GIB, MIB},
        tests::meter::{Meter, START, Used},
    },
};
use now::Now;
use std::collections::HashMap;

/// Seconds, and how many of them in a hundred have to speak for the sentence.
fn window(variant: V) -> (usize, usize) {
    match variant {
        V::MemLowNamed | V::MemLowGrowing | V::MemLow | V::MemCommit | V::MemCommitEvent => {
            (20, 70)
        }
        V::DiskSlow | V::DiskSilent => (30, 75),
        V::ThrottleHeat | V::ThrottlePower | V::ThrottleSaver => (40, 75),
        V::UpdateRestart => (1, 100),
        _ => match variant.rule().map_or(0, |rule| rule.number()) {
            2 | 3 => (20, 75),
            5 | 6 => (30, 50),
            8 => (30, 70),
            9 => (15, 60),
            11 => (30, 75),
            _ => (1, 100),
        },
    }
}

/// Everything that was seen in one story.
pub(super) struct Seen {
    seconds: Vec<Second>,
}

#[derive(Default)]
struct Second {
    signs: Vec<V>,
    calm: bool,
    /// The values, for the message of a test that fails.
    values: String,
}

impl Seen {
    pub(super) fn last_second(&self) -> usize {
        self.seconds.len() - 1
    }

    pub(super) fn at(&self, second: usize) -> &str {
        &self.seconds[second].values
    }

    pub(super) fn shows(&self, variant: V, end: usize) -> bool {
        let (long, share) = window(variant);
        let from = (end + 1).saturating_sub(long);
        let speaks = self.seconds[from..=end].iter();
        let speaks = speaks.filter(|second| second.signs.contains(&variant));
        speaks.count() * 100 >= long * share
    }

    pub(super) fn first_sign_of_trouble(&self) -> Option<(usize, V)> {
        (0..self.seconds.len()).find_map(|end| {
            let signs = self.seconds[end].signs.iter();
            let mut shown = signs.filter(|variant| self.shows(**variant, end));
            shown.next().map(|variant| (end, *variant))
        })
    }

    /// Inside the limits for most of the last ten seconds.
    pub(super) fn ends_calm(&self) -> bool {
        let last = self.seconds.iter().rev().take(10);
        last.filter(|second| second.calm).count() >= 9
    }
}

pub(super) fn watch(scenario: &Scenario, seed: u64) -> Seen {
    Referee::at(scenario, seed, 0).watch(scenario.length_s())
}

pub(super) struct Referee {
    meter: Meter,
    /// How long each app has not answered, in seconds.
    hung: HashMap<usize, u64>,
    offline_s: u64,
    /// How long an app has kept the graphics card busy, in seconds.
    graphics_s: u64,
    was_online: bool,
    /// The least that each process had promised memory for, in every ten minutes.
    promised: HashMap<ProcId, Vec<u64>>,
    /// Segments that were sent, and sent again, in each second.
    segments: Vec<(f64, f64)>,
    events: Vec<SysEvent>,
}

impl Referee {
    /// `later` moves the story to another time of the day.
    pub(super) fn at(scenario: &Scenario, seed: u64, later: u64) -> Self {
        Self {
            meter: Meter::starting(scenario, seed, START + later as i64),
            hung: HashMap::new(),
            offline_s: 0,
            graphics_s: 0,
            was_online: false,
            promised: HashMap::new(),
            segments: Vec::new(),
            events: Vec::new(),
        }
    }

    pub(super) fn watch(mut self, seconds: u64) -> Seen {
        self.meter.read(0);
        let first = self.meter.read(150);
        self.events
            .extend(first.into_iter().flat_map(|tick| tick.events));
        let seconds = (1..=seconds).map(|second| self.second(second)).collect();
        Seen { seconds }
    }

    fn second(&mut self, second: u64) -> Second {
        let Some(tick) = self.meter.read(second * 1000) else {
            return Second::default();
        };
        self.events.extend(&tick.events);
        let world = self.meter.world();
        let measured = &self.meter.measured;
        let units = world.units.len();
        let mut by_unit = vec![Used::default(); units];
        let mut private = vec![0; units];
        for process in &world.processes {
            let used = measured.processes.get(&process.id).copied();
            let used = used.unwrap_or_default();
            let sum = &mut by_unit[process.unit];
            if process.priority() >= 8 {
                sum.processor += used.processor;
            }
            sum.thread = sum.thread.max(used.thread);
            sum.disk += used.disk;
            sum.io += used.io;
            sum.network += used.network;
            private[process.unit] += process.private;
        }
        let now = Now {
            measured,
            by_unit: &by_unit,
            private: &private,
            front: world.now.front,
            referee: self,
            load: measured.load - measured.spare,
            paging: (measured.pages * measured.disks[0].latency_ms / 1000.0).min(1.0),
        };
        let mut signs = Vec::new();
        now.memory(&mut signs);
        now.processor(&mut signs);
        now.disks(&mut signs);
        now.slowed_down(&mut signs);
        now.update(&mut signs);
        now.antivirus(&mut signs);
        now.graphics(&mut signs);
        now.startup(second, &mut signs);
        now.space(&mut signs);
        let calm = now.is_calm();
        let values = now.values(second);
        self.graphics(&mut signs);
        self.growth(second, &mut signs);
        self.network(&by_unit, &mut signs);
        self.windows(&mut signs);
        Second {
            signs,
            calm,
            values,
        }
    }

    /// Without a window the apps are asked for a minute. Then the name gets too old.
    fn graphics(&mut self, signs: &mut [V]) {
        const KNOWN_S: u64 = 20 + 60 + 25;
        let named = signs.iter_mut().find(|sign| **sign == V::GpuBusy);
        self.graphics_s = if named.is_some() {
            self.graphics_s + 1
        } else {
            0
        };
        if let Some(named) = named.filter(|_| self.graphics_s > KNOWN_S) {
            *named = V::GpuBusyGeneric;
        }
    }

    fn growth(&mut self, second: u64, signs: &mut Vec<V>) {
        let block = (second / 600) as usize;
        for process in &self.meter.world().processes {
            let blocks = self.promised.entry(process.id).or_default();
            blocks.resize(block + 1, u64::MAX);
            blocks[block] = blocks[block].min(process.commit);
        }
        if !second.is_multiple_of(60) {
            return;
        }
        let memory = self.meter.world().pc.memory;
        for blocks in self.promised.values() {
            // Not those that have ended, and only since they were there.
            let Some(whole) = blocks.get(..block) else {
                continue;
            };
            let before = whole.iter().take_while(|least| **least == u64::MAX);
            let whole = &whole[before.count()..];
            let spans = [whole.len(), 25, 13, 7].into_iter();
            let mut spans = spans.filter(|span| (7..=whole.len()).contains(span));
            let grows = spans.find(|span| steady(&whole[whole.len() - span..], memory));
            match grows {
                Some(..=12) => signs.push(V::MemGrowingMinutes),
                Some(_) => signs.push(V::MemGrowingHours),
                None => {}
            }
        }
    }

    fn network(&mut self, by_unit: &[Used], signs: &mut Vec<V>) {
        let measured = &self.meter.measured;
        let pc = &self.meter.world().pc;
        let full = measured.received.max(measured.sent);
        if full >= 0.8 {
            let traffic: Vec<f64> = by_unit.iter().map(|used| used.network).collect();
            let all: f64 = traffic.iter().sum();
            let adapter =
                (measured.received * pc.link.0 as f64 + measured.sent * pc.link.1 as f64) / 8.0;
            let fits = (0.5..1.5).contains(&(all / adapter));
            let named = pc.service && fits && strongest(&traffic, all).is_some();
            signs.push(if named { V::NetFullNamed } else { V::NetFull });
        }
        self.segments.push((measured.segments, measured.sent_again));
        let last = self.segments.iter().rev().take(30);
        let (sent, again) = last.fold((0.0, 0.0), |sum, now| (sum.0 + now.0, sum.1 + now.1));
        if sent >= 500.0 && again / (sent + again) >= 0.05 && self.segments.len() >= 30 {
            signs.push(V::NetLoss);
        }
        let online = self.meter.newest.online.as_ref();
        let online = online.is_some_and(|online| online.data == Ok(true));
        self.was_online |= online;
        self.offline_s = if online { 0 } else { self.offline_s + 1 };
        if self.was_online && self.offline_s >= 10 {
            signs.push(V::NetOffline);
        }
    }

    fn windows(&mut self, signs: &mut Vec<V>) {
        let world = self.meter.world();
        let windows = self.meter.newest.windows.as_ref().unwrap();
        let mut hung = HashMap::new();
        for window in &windows.data.as_ref().unwrap().hung {
            let owner = world
                .processes
                .iter()
                .find(|process| process.id.pid == window.pid);
            let owner = owner.unwrap();
            let sleeps = owner.suspended && owner.card.package.is_some();
            if !sleeps && window.debugged.value() != Some(&true) {
                let before = self.hung.get(&owner.unit).copied().unwrap_or_default();
                hung.insert(owner.unit, before + 1);
            }
        }
        self.hung = hung;
        match self.hung.values().filter(|long| **long >= 5).count() {
            0 => {}
            1 => signs.push(V::HungNamed),
            _ => signs.push(V::HungMany),
        }
    }
}

/// Grows nearly all the time, and by enough to matter.
fn steady(blocks: &[u64], memory: u64) -> bool {
    let (first, last) = (blocks[0], blocks[blocks.len() - 1]);
    let growth = last.saturating_sub(first);
    let hours = (blocks.len() - 1) as u64 as f64 / 6.0;
    let enough = (500 * MIB).max((memory / 20).min(GIB));
    let per_hour = (100 * MIB).max((memory / 100).min(300 * MIB));
    let pairs = || blocks.windows(4).map(|pair| (pair[0], pair[3]));
    let rising = pairs().filter(|(before, after)| after > before).count();
    let newest = pairs()
        .next_back()
        .is_some_and(|(before, after)| after > before);
    let biggest = pairs()
        .map(|(before, after)| after.saturating_sub(before))
        .max();
    let drops = blocks
        .windows(2)
        .map(|pair| pair[0].saturating_sub(pair[1]));
    last > 200 * MIB
        && growth >= enough
        && growth as f64 / hours >= per_hour as f64
        && last as f64 >= 1.5 * first as f64
        && rising * 5 >= pairs().count() * 4
        && newest
        && biggest.unwrap_or(0) as f64 <= 0.6 * growth as f64
        && drops.max().unwrap_or(0) as f64 <= 0.2 * growth as f64
}

/// The one with at least half of the whole and clearly more than the next one.
fn strongest(values: &[f64], whole: f64) -> Option<usize> {
    let most = |without: Option<usize>| {
        let others = (0..values.len()).filter(|place| Some(*place) != without);
        others.max_by(|a, b| values[*a].total_cmp(&values[*b]))
    };
    let first = most(None)?;
    let second = most(Some(first)).map_or(0.0, |place| values[place]);
    (values[first] >= 0.5 * whole && values[first] >= 1.5 * second).then_some(first)
}
