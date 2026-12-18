//! What happened on the simulated PC in the 30 days before the story.
//!
//! Nobody plays these days second by second. What the apps do on average gives the use in every
//! five minutes. From there it is spread over the finer steps in such a way that the steps always
//! add up to the stretch that they come from. So all tiers of the history tell the same story.

mod events;
mod groups;
#[cfg(test)]
mod tests;
mod times;

use super::{
    noise::Noise,
    pc::Pc,
    world::{RECEIVED, USUAL_TRANSFER, World, day_of},
};
use crate::{
    history::{
        AppMeans, AppTotal, Bucket, Metric, NetTotal, Past, Resource, TIERS, Tier, TimeRange,
    },
    model::{AppKey, AppKind, GpuKind, Mono},
};
use events::Event;
use groups::{Group, Use};
use std::{collections::BTreeMap, iter};
use times::{DAY, Times, overlap, range};

/// The coarsest tier. Its steps are the blocks of which the past is made.
const COARSEST: usize = TIERS.len() - 1;
const BLOCK: i64 = TIERS[COARSEST].step_s as i64;

/// The share of the processor time that drivers need on a usual day.
const DRIVERS: f64 = 0.003;

/// In the order in which a store wants it: each kind from the oldest to the newest.
pub(super) fn past(pc: &Pc, seed: u64, start: i64) -> impl Iterator<Item = Past> + use<> {
    let invented = Invented::new(pc, seed, start);
    let runs = invented.times.runs.clone().into_iter().map(Past::Run);
    let whole = invented.verdicts().into_iter().chain(invented.days());
    runs.chain(whole)
        .chain((0..TIERS.len()).flat_map(move |tier| invented.tier(tier)))
}

struct Invented {
    /// When the story begins, and with it what is really measured.
    start: i64,
    noise: Noise,
    machine: Machine,
    times: Times,
    groups: Vec<Group>,
    events: Vec<Event>,
    /// In this run the graphics card said nothing.
    without_graphics: Option<usize>,
    /// In this one Windows did not count what the disks do.
    without_disks: Option<usize>,
}

/// What counts about the PC. Sizes are in bytes.
struct Machine {
    processors: f64,
    installed: f64,
    /// What Windows itself has of the memory, and what several programs share.
    taken: f64,
    /// What Windows has promised to itself, and to a program for every byte that it has.
    promised: (f64, f64),
    /// How long the disk of Windows needs for a small transfer.
    latency_ms: f64,
    /// The share of the time in which it brings back memory.
    paging: f64,
    /// Memory of its own that the graphics card uses. `None`: there is no card, or it says nothing.
    graphics: Option<f64>,
    /// Since when somebody has measured the network for every app.
    service_since: Option<i64>,
    battery: bool,
}

/// Five minutes in which something was measured, without what the events change.
struct Block {
    time: TimeRange,
    run: usize,
    uses: Vec<Use>,
    /// How restless the PC was. 1 is usual.
    mood: f64,
    /// The events that touch it.
    events: Vec<usize>,
}

/// What was used in a stretch of time, on average over the seconds in which something was measured.
struct Seen {
    cov_s: i64,
    groups: Vec<Use>,
    sum: Use,
    pc: [f64; Metric::ALL.len()],
}

impl Seen {
    fn get(&self, metric: Metric) -> f64 {
        self.pc[metric as usize]
    }
}

impl Invented {
    fn new(pc: &Pc, seed: u64, start: i64) -> Self {
        let world = World::new(pc.clone(), Vec::new(), seed, start, Mono(pc.up_s * 1000));
        let noise = Noise::new(seed).named("past");
        // The program starts by itself, a little after the sign-in.
        let since = start.saturating_sub_unsigned(pc.signed_in_s) + 40;
        let times = Times::before(start, since, noise.named("times"));
        let about = |days: i64| {
            let wanted = start - days * DAY;
            let earlier = times.runs.iter().enumerate();
            let earlier = earlier.filter(|(_, run)| run.end < start - DAY);
            let nearest = earlier.min_by_key(|(_, run)| (run.start - wanted).abs());
            nearest.map(|(place, _)| place)
        };
        let mut invented = Self {
            start,
            machine: Machine::new(&world, start),
            groups: groups::groups(&world, noise),
            events: Vec::new(),
            without_graphics: about(6),
            without_disks: about(20),
            times,
            noise,
        };
        invented.add_events();
        invented
    }

    /// The places of everybody as if nothing were special, for [`Self::seen`].
    fn evenly(&self) -> Vec<f64> {
        vec![1.0; self.groups.len() + 1]
    }

    fn blocks(&self, from: i64) -> impl Iterator<Item = Block> {
        let first = from.div_euclid(BLOCK) * BLOCK;
        let starts = iter::successors(Some(first), |start| Some(start + BLOCK));
        let starts = starts.take_while(|start| *start < self.start);
        starts.filter_map(|start| self.block(start))
    }

    /// `None` if nothing was measured in these five minutes.
    fn block(&self, start: i64) -> Option<Block> {
        let time = range(start, start + BLOCK);
        if self.times.covered(time) == 0 {
            return None;
        }
        let run = self.times.run_at(time)?;
        let events = self.events.iter().enumerate();
        let events = events.filter(|(_, event)| overlap(event.time, time) > 0);
        let events: Vec<usize> = events.map(|(place, _)| place).collect();
        let number = start.div_euclid(BLOCK) as u64;
        let of = |(place, group): (usize, &Group)| {
            let acts = events
                .iter()
                .any(|event| self.events[*event].who.contains(&place));
            if !acts && !self.was_there(group, run, time) {
                return Use::default();
            }
            let usual = group.usual;
            let day = day_of(!group.is_app(), start);
            let mood = day * (0.4 + group.noise.drift(number, 4));
            // Once in a while it has more to do, for up to an hour.
            let work = mood + day * group.noise.named("work").burst(number, 24, 0.4) * 2.0;
            Use {
                cpu: usual.cpu * work,
                memory: usual.memory * (0.98 + 0.04 * group.noise.of(1).drift(number, 12)),
                io: usual.io * work,
                gpu: usual.gpu * mood,
                net: usual.net * work,
            }
        };
        Some(Block {
            uses: self.groups.iter().enumerate().map(of).collect(),
            time,
            run,
            mood: 0.4 + 1.2 * self.noise.named("mood").drift(number, 3),
            events,
        })
    }

    /// Whether it runs on a usual day, and had been opened by then.
    fn was_there(&self, group: &Group, run: usize, time: TimeRange) -> bool {
        let run = self.times.runs[run];
        match group.opened {
            None => group.usual != Use::default(),
            Some(opened) if run.end == self.start => opened < time.end,
            Some(_) => {
                // People do not need all of their apps every day.
                let dice = group.noise.of(run.start as u64);
                let late = dice.between(1, 0.0, 0.25) * (run.end - run.start) as f64;
                dice.at(0) < 0.75 && run.start + (late as i64) < time.end
            }
        }
    }

    /// Spreads the work of a stretch of time over the steps of a finer tier. `by` says for each
    /// group, and last for the PC itself, how much it did in this stretch compared with its block.
    fn spread(
        &self,
        time: TimeRange,
        (from, to): (usize, usize),
        by: &[f64],
        each: &mut dyn FnMut(TimeRange, &[f64]),
    ) {
        if from == to {
            return each(time, by);
        }
        let step = TIERS[from - 1].step_s;
        let starts = (time.start..time.end).step_by(step as usize);
        let parts: Vec<(TimeRange, f64)> = starts
            .map(|start| range(start, start + i64::from(step)))
            .map(|part| (part, self.times.covered(part) as f64))
            .filter(|(_, cov)| *cov > 0.0)
            .collect();
        let covered: f64 = parts.iter().map(|(_, cov)| cov).sum();
        let number = |part: TimeRange| part.start.div_euclid(step.into()) as u64;
        let pc = self.noise.named("parts").of(step.into());
        let all = self.groups.iter().map(|group| group.noise).chain([pc]);

        let mut next = vec![by.to_vec(); parts.len()];
        for (place, noise) in all.enumerate() {
            let noise = noise.of(step.into());
            let weight = |(part, _): &(TimeRange, f64)| {
                let number = number(*part);
                let more = if noise.of(2).at(number) < 0.06 {
                    1.2
                } else {
                    0.0
                };
                // What the user does wakes everybody at once.
                (0.8 + 0.4 * pc.at(number)) * (0.5 + noise.drift(number, 2) + more)
            };
            let weights: Vec<f64> = parts.iter().map(weight).collect();
            let sum: f64 = weights
                .iter()
                .zip(&parts)
                .map(|(weight, (_, cov))| weight * cov)
                .sum();
            for (by, weight) in next.iter_mut().zip(weights) {
                by[place] *= weight * covered / sum;
            }
        }
        for ((part, _), by) in parts.iter().zip(next) {
            self.spread(*part, (from - 1, to), &by, each);
        }
    }

    fn seen(&self, block: &Block, time: TimeRange, by: &[f64]) -> Seen {
        let cov_s = self.times.covered(time);
        let events = block.events.iter().map(|event| &self.events[*event]);
        let events = events.map(|event| (event, overlap(event.time, time) as f64 / cov_s as f64));
        let events: Vec<(&Event, f64)> = events.filter(|(_, part)| *part > 0.0).collect();
        let offline = events.iter().filter(|(event, _)| event.effect.offline);
        let connected = 1.0 - offline.map(|(_, part)| part).sum::<f64>();

        let of = |(uses, by): (&Use, &f64)| Use {
            cpu: uses.cpu * by,
            // Memory does not come and go with the work, and pictures are drawn evenly.
            memory: uses.memory * (1.0 + 0.012 * (by - 1.0)),
            io: uses.io * by,
            gpu: uses.gpu * (1.0 + 0.5 * (by - 1.0)),
            net: uses.net * by * connected,
        };
        let mut groups: Vec<Use> = block.uses.iter().zip(by).map(of).collect();
        let low = groups.iter().zip(&self.groups);
        let low = low.map(|(uses, group)| uses.cpu * group.low).sum();
        let transfers = groups.iter().map(|uses| uses.io).sum::<f64>() / USUAL_TRANSFER;

        let machine = &self.machine;
        let mood = block.mood * by[self.groups.len()];
        let mut pc = [0.0; Metric::ALL.len()];
        for (metric, usual) in [
            (Metric::CpuLow, low),
            (Metric::CpuLimit, 1.0),
            (Metric::Paging, machine.paging * mood),
            (Metric::DiskBusy, transfers * machine.latency_ms / 1000.0),
            (
                Metric::DiskLatency,
                machine.latency_ms * (0.8 + 0.25 * mood),
            ),
            (
                Metric::GpuMemory,
                machine.graphics.unwrap_or_default() * (0.98 + 0.02 * mood),
            ),
            (Metric::Resent, 0.0006 * mood),
        ] {
            pc[metric as usize] = usual;
        }
        for (event, part) in events {
            let effect = &event.effect;
            let uses = effect.uses_in(event.time, time);
            for who in &event.who {
                groups[*who].add(uses, part);
            }
            if effect.low {
                pc[Metric::CpuLow as usize] += uses.cpu * event.who.len() as f64 * part;
            }
            for (metric, more) in &effect.pc {
                pc[*metric as usize] += more * part;
            }
        }

        let add_up = |groups: &[Use]| {
            let mut sum = Use::default();
            groups.iter().for_each(|uses| sum.add(*uses, 1.0));
            sum
        };
        // Nobody gets more than there is.
        let sum = add_up(&groups);
        let (cpu, gpu) = (
            sum.cpu.max(1.0 - DRIVERS) / (1.0 - DRIVERS),
            sum.gpu.max(1.0),
        );
        for uses in &mut groups {
            uses.cpu /= cpu;
            uses.gpu /= gpu;
        }
        let sum = add_up(&groups);
        let free = machine.installed - machine.taken - sum.memory;
        for (metric, value) in [
            (Metric::Cpu, sum.cpu + DRIVERS),
            (Metric::MemAvailable, free.max(machine.installed / 80.0)),
            (
                Metric::Commit,
                machine.promised.0 + machine.promised.1 * sum.memory,
            ),
            (Metric::DiskRead, sum.io * 0.6),
            (Metric::DiskWrite, sum.io * 0.4),
            (Metric::Gpu, sum.gpu),
            (Metric::NetReceive, sum.net * RECEIVED),
            (Metric::NetSend, sum.net * (1.0 - RECEIVED)),
        ] {
            pc[metric as usize] = value;
        }
        for metric in [Metric::CpuLow, Metric::DiskBusy, Metric::Paging] {
            pc[metric as usize] = pc[metric as usize].min(1.0);
        }
        Seen {
            cov_s,
            groups,
            sum,
            pc,
        }
    }

    fn tier(&self, place: usize) -> Vec<Past> {
        let tier = &TIERS[place];
        let from = self.start - i64::from(tier.kept_s);
        let mut pieces = Vec::new();
        for block in self.blocks(from) {
            let way = (COARSEST, place);
            self.spread(block.time, way, &self.evenly(), &mut |time, by| {
                if time.start >= from {
                    pieces.push(self.piece(tier, &block, time, by));
                }
            });
        }
        pieces
    }

    fn piece(&self, tier: &Tier, block: &Block, time: TimeRange, by: &[f64]) -> Past {
        let seen = self.seen(block, time, by);
        // Without a single transfer nobody can say how long one takes.
        let still = seen.sum.io * (seen.cov_s as f64) < USUAL_TRANSFER;
        let is_there = |metric: &&Metric| match metric {
            Metric::Gpu | Metric::GpuMemory => self.graphics_speaks(block.run),
            Metric::DiskLatency if still => false,
            Metric::DiskBusy | Metric::DiskLatency => self.without_disks != Some(block.run),
            // Nothing was sent, so nothing can have been lost.
            Metric::Resent => seen.sum.net > 0.0,
            _ => true,
        };
        let values = Metric::ALL.iter().filter(is_there);
        let values = values.map(|metric| (*metric, seen.get(*metric) as f32));
        Past::Bucket {
            step_s: tier.step_s,
            bucket: Bucket {
                t: time.start,
                cov_s: seen.cov_s as u32,
                values: values.collect(),
            },
            apps: self.apps(&seen, tier.apps, block),
        }
    }

    /// Those that used the most, and the others together. An app counts by the largest of its
    /// shares, as in the stores.
    fn apps(&self, seen: &Seen, most: usize, block: &Block) -> Vec<AppMeans> {
        const RANKED: [Resource; 4] =
            [Resource::Cpu, Resource::Memory, Resource::Io, Resource::Gpu];
        let share = |uses: &Use| {
            let shares = RANKED.map(|what| uses.get(what) / seen.sum.get(what).max(1e-9));
            shares.into_iter().fold(0.0, f64::max)
        };
        let mut ranked: Vec<(f64, usize)> = seen.groups.iter().map(share).zip(0..).collect();
        ranked.retain(|(share, _)| *share > 0.0);
        ranked.sort_by(|one, other| other.0.total_cmp(&one.0).then(one.1.cmp(&other.1)));
        let mut others = Use::default();
        for (_, place) in ranked.iter().skip(most) {
            others.add(seen.groups[*place], 1.0);
        }

        let is_there = |what: &&Resource| match what {
            Resource::Gpu => self.graphics_speaks(block.run),
            Resource::Net => self.measures_network(block.time),
            _ => true,
        };
        let values = |uses: Use| {
            let there = Resource::ALL.iter().filter(is_there);
            there.map(|what| (*what, uses.get(*what) as f32)).collect()
        };
        let own = ranked.iter().take(most).map(|(_, place)| {
            let group = &self.groups[*place];
            AppMeans {
                key: group.key.clone(),
                name: group.name.clone(),
                kind: group.kind,
                values: values(seen.groups[*place]),
            }
        });
        own.chain([AppMeans {
            key: AppKey::of_program(None, "*"),
            name: "".into(),
            kind: AppKind::Others,
            values: values(others),
        }])
        .collect()
    }

    fn graphics_speaks(&self, run: usize) -> bool {
        self.machine.graphics.is_some() && self.without_graphics != Some(run)
    }

    fn measures_network(&self, time: TimeRange) -> bool {
        let since = self.machine.service_since;
        since.is_some_and(|since| since <= time.start)
    }

    /// What everybody used on each day, counted in UTC.
    fn days(&self) -> Vec<Past> {
        let mut days: BTreeMap<(i64, usize), AppTotal> = BTreeMap::new();
        let evenly = self.evenly();
        for block in self.blocks(self.start - i64::from(TIERS[COARSEST].kept_s)) {
            let seen = self.seen(&block, block.time, &evenly);
            let day = block.time.start.div_euclid(DAY) * DAY;
            let cov_s = seen.cov_s as u32;
            let times = |rate: f64| (rate * f64::from(cov_s)) as u64;
            for (place, uses) in seen.groups.iter().enumerate() {
                if *uses == Use::default() {
                    continue;
                }
                let group = &self.groups[place];
                let total = days.entry((day, place)).or_insert_with(|| AppTotal {
                    key: group.key.clone(),
                    name: group.name.clone(),
                    kind: group.kind,
                    publisher: group.publisher.clone(),
                    cov_s: 0,
                    cpu_ms: 0,
                    io: 0,
                    net: None,
                });
                total.cov_s += cov_s;
                total.cpu_ms += times(uses.cpu * self.machine.processors * 1000.0);
                total.io += times(uses.io);
                if self.measures_network(block.time) {
                    let net = total.net.get_or_insert(NetTotal {
                        cov_s: 0,
                        rx: 0,
                        tx: 0,
                        metered: 0,
                    });
                    net.cov_s += cov_s;
                    net.rx += times(uses.net * RECEIVED);
                    net.tx += times(uses.net * (1.0 - RECEIVED));
                }
            }
        }
        let days = days.into_iter();
        days.map(|((start, _), total)| Past::Day { start, total })
            .collect()
    }
}

impl Machine {
    fn new(world: &World, start: i64) -> Self {
        let sum = |of: fn(&super::world::Process) -> u64| -> f64 {
            world.processes.iter().map(of).sum::<u64>() as f64
        };
        let private = sum(|process| process.private);
        let commit = sum(|process| process.commit);
        let cards = world.pc.graphics.iter().zip(&world.graphics);
        let mut cards = cards.filter(|(card, _)| card.kind == GpuKind::Gpu && card.speaks);
        let latency_ms = world.disks[0].usual_latency_ms();
        Self {
            processors: world.pc.logical.into(),
            installed: world.pc.memory as f64,
            taken: world.occupied() as f64 - private,
            promised: (world.memory.promised as f64 - commit, commit / private),
            latency_ms,
            paging: world.usual_page_reads() * latency_ms / 1000.0,
            graphics: cards.next().map(|(_, now)| now.dedicated as f64),
            // The user installed it later than the program itself.
            service_since: world.pc.service.then_some(start - 12 * DAY),
            battery: world.pc.battery.is_some(),
        }
    }
}
