//! For which sentences the values of a single second speak.

use super::{Referee, V, steady, strongest};
use crate::{
    model::{GpuKind, Media, ProcClass, SignalId, SysEvent, ThermalSample},
    sim::{
        pc::{GIB, MIB},
        tests::meter::{DiskUsed, Measured, Used},
        world::{Process, TICKS_PER_S},
    },
};
use std::{collections::HashMap, fmt::Write};

/// One second and everything that was measured in it.
pub(super) struct Now<'a> {
    pub(super) referee: &'a Referee,
    pub(super) measured: &'a Measured,
    pub(super) by_unit: &'a [Used],
    /// Private memory.
    pub(super) private: &'a [u64],
    pub(super) front: Option<usize>,
    /// Without what nobody else wants.
    pub(super) load: f64,
    pub(super) paging: f64,
}

impl Now<'_> {
    fn hides(&self, signal: SignalId) -> bool {
        self.referee.meter.world().now.hidden.contains(&signal)
    }

    /// So slow has a disk to be, in milliseconds.
    fn slow(&self, place: usize) -> f64 {
        match self.referee.meter.world().pc.disks[place].media {
            Media::Ssd => 10.0,
            _ => 25.0,
        }
    }

    pub(super) fn is_calm(&self) -> bool {
        let total = self.referee.meter.world().pc.memory;
        let available = self.measured.available;
        let disk = self.measured.disks[0];
        self.load < 0.6
            && (available * 100 > total * 15 || available >= 4 * GIB || self.paging < 0.03)
            && (disk.active < 0.7 || disk.latency_ms < self.slow(0) / 2.0)
    }

    pub(super) fn memory(&self, signs: &mut Vec<V>) {
        let total = self.referee.meter.world().pc.memory;
        let available = self.measured.available;
        let low = available < (total / 10).min(4_000_000_000) && self.paging > 0.1;
        let none = available < (total / 100).max(500_000_000.min(total / 10));
        if low || none {
            let private: Vec<f64> = self.private.iter().map(|bytes| *bytes as f64).collect();
            let biggest = strongest(&private, 0.5 * total as f64);
            let blocks = biggest.and_then(|unit| {
                let mut members = self.referee.meter.world().processes.iter();
                let grown = members.find(|process| process.unit == unit && process.commit > GIB)?;
                self.referee.promised.get(&grown.id)
            });
            let grows = blocks.is_some_and(|blocks| {
                let whole = &blocks[..blocks.len() - 1];
                whole.len() >= 7 && steady(&whole[whole.len() - 7..], total)
            });
            signs.push(match biggest {
                Some(_) if grows => V::MemLowGrowing,
                Some(_) => V::MemLowNamed,
                None => V::MemLow,
            });
        }
        let reported = |event: &SysEvent| event.signal == SignalId::EvLowCommit;
        if self.measured.promised >= 0.9 {
            signs.push(V::MemCommit);
        } else if self.referee.events.iter().any(reported) {
            signs.push(V::MemCommitEvent);
        }
    }

    pub(super) fn processor(&self, signs: &mut Vec<V>) {
        let front = self.front;
        if self.load >= 0.85 {
            let shares: Vec<f64> = self.by_unit.iter().map(|used| used.processor).collect();
            signs.push(match strongest(&shares, self.load) {
                _ if self.hides(SignalId::ProcList) => V::CpuBusy,
                Some(app) if Some(app) == front => V::CpuForeground,
                Some(_) => V::CpuNamed,
                None => V::CpuMany,
            });
        } else if front.is_some_and(|app| self.by_unit[app].thread >= 0.9) {
            signs.push(V::CpuOneCore);
        }
        if self.measured.interrupts >= 0.15 || self.measured.interrupts_on_one >= 0.8 {
            signs.push(V::CpuDriver);
        }
    }

    pub(super) fn disks(&self, signs: &mut Vec<V>) {
        for (place, disk) in self.measured.disks.iter().enumerate() {
            if disk.latency_ms >= 100.0
                && disk.active >= 0.5
                && disk.transfers <= 50.0
                && place == 0
            {
                // One that needs seconds for a request finishes none in most of them.
                signs.push(V::DiskSlow);
                if disk.transfers == 0.0 {
                    signs.push(V::DiskSilent);
                }
            }
            if disk.active < 0.9 || disk.latency_ms < self.slow(place) {
                continue;
            }
            // Only the first one has Windows on it.
            signs.push(if place > 0 {
                V::DiskBusyOther
            } else {
                self.who_keeps_the_disk_busy(disk)
            });
        }
    }

    fn who_keeps_the_disk_busy(&self, disk: &DiskUsed) -> V {
        let world = self.referee.meter.world();
        let physical = !self.hides(SignalId::ProcDisk);
        let bytes = |used: &Used| if physical { used.disk } else { used.io };
        let bytes: Vec<f64> = self.by_unit.iter().map(bytes).collect();
        let all: f64 = bytes.iter().sum();
        let Some(unit) = strongest(&bytes, all) else {
            return V::DiskBusy;
        };
        let mut members = world
            .processes
            .iter()
            .filter(|process| process.unit == unit);
        if members.any(|process| process.class == ProcClass::System) {
            return V::DiskBusy;
        }
        let on_all: f64 = self.measured.disks.iter().map(|disk| disk.bytes).sum();
        match physical {
            true if disk.bytes >= 0.8 * on_all => V::DiskBusyNamed,
            true => V::DiskBusyLikely,
            false if (0.5..1.5).contains(&(bytes[unit] / disk.bytes)) => V::DiskBusyLikely,
            false => V::DiskBusy,
        }
    }

    pub(super) fn slowed_down(&self, signs: &mut Vec<V>) {
        let now = &self.referee.meter.world().now;
        if self.measured.load < 0.5 {
            return;
        }
        match now.limit {
            Some((speed, ThermalSample::HEAT)) if speed <= 0.8 => signs.push(V::ThrottleHeat),
            Some((speed, _)) if speed <= 0.8 => signs.push(V::ThrottlePower),
            _ if now.saver => signs.push(V::ThrottleSaver),
            _ => {}
        }
    }

    /// What these processes take together: processors and bytes.
    fn together(&self, belongs: impl Fn(&Process) -> bool) -> Used {
        let mut sum = Used::default();
        for process in &self.referee.meter.world().processes {
            if belongs(process)
                && let Some(used) = self.measured.processes.get(&process.id)
            {
                sum.processor += used.processor;
                sum.io += used.io;
            }
        }
        sum
    }

    /// Whether Windows has reported that it began and not yet that it ended, and the report is not
    /// older than this, nor than the last start.
    fn goes_on(&self, signal: SignalId, begins: u16, hours: u64) -> bool {
        let world = self.referee.meter.world();
        let now = world.time_of(world.second(), 0);
        let mut events = self
            .referee
            .events
            .iter()
            .filter(|event| event.signal == signal);
        let last = events.next_back();
        last.is_some_and(|event| {
            let age = now.since(event.at).as_secs();
            event.event_id == begins && age <= hours * 3600 && age <= world.pc.up_s + world.second()
        })
    }

    /// `[of the processors, of the bytes while the disk works]`.
    fn weight(&self, used: Used) -> [f64; 2] {
        let all: f64 = self.by_unit.iter().map(|used| used.io).sum();
        let busy = self.measured.disks[0].active >= 0.7;
        [used.processor, if busy { used.io / all } else { 0.0 }]
    }

    pub(super) fn update(&self, signs: &mut Vec<V>) {
        let world = self.referee.meter.world();
        let goes_on = self.goes_on(SignalId::EvUpdate, 43, 2);
        let alone = |process: &Process| {
            let [service] = process.card.services[..] else {
                return false;
            };
            ["wuauserv", "UsoSvc", "TrustedInstaller"].contains(&service)
        };
        let used = self.together(|process| alone(process) || *process.card.file == *"TiWorker.exe");
        let [processor, bytes] = self.weight(used);
        // Of two reasons the sentence names the one that is further above its limit.
        let further = (processor - 0.15) / 0.45 >= (bytes - 0.3) / 0.5;
        if processor >= 0.15 && (further || (processor >= 0.6 && bytes >= 0.8)) {
            signs.push(if goes_on {
                V::UpdateInstalling
            } else {
                V::UpdateMaintenance
            });
        } else if bytes >= 0.3 {
            signs.push(if goes_on {
                V::UpdateInstallingDisk
            } else {
                V::UpdateMaintenanceDisk
            });
        } else if goes_on && !world.processes.iter().any(alone) && !self.is_calm() {
            signs.push(V::UpdateRunning);
        }
        if world.now.restart_pending {
            signs.push(V::UpdateRestart);
        }
    }

    pub(super) fn antivirus(&self, signs: &mut Vec<V>) {
        let goes_on = self.goes_on(SignalId::EvDefender, 1000, 4);
        let used = self.together(|process| process.card.services.contains(&"WinDefend"));
        let [processor, bytes] = self.weight(used);
        if self.hides(SignalId::SvcPids) {
            if goes_on && !self.is_calm() {
                signs.push(V::AvScanPlain);
            }
        } else if goes_on && processor >= 0.1 {
            signs.push(V::AvScan);
        } else if goes_on && bytes >= 0.3 {
            signs.push(V::AvScanDisk);
        } else if !goes_on && processor >= 0.15 {
            signs.push(V::AvBusy);
        }
    }

    pub(super) fn graphics(&self, signs: &mut Vec<V>) {
        let world = self.referee.meter.world();
        for (card, graphics) in world.pc.graphics.iter().enumerate() {
            if graphics.kind != GpuKind::Gpu || !graphics.speaks {
                continue;
            }
            let mut engines: HashMap<usize, Vec<f64>> = HashMap::new();
            for process in &world.processes {
                for ((on, engine), counter) in &process.engines {
                    if *on == card {
                        let shares = engines.entry(*engine);
                        let shares = shares.or_insert_with(|| vec![0.0; world.units.len()]);
                        shares[process.unit] += counter.step() as f64 / TICKS_PER_S as f64;
                    }
                }
            }
            for shares in engines.values() {
                let all: f64 = shares.iter().sum();
                if all >= 0.95 {
                    signs.push(match strongest(shares, all) {
                        Some(app) if Some(app) == self.front => V::GpuOwn,
                        Some(_) => V::GpuBusy,
                        None => V::GpuBusyGeneric,
                    });
                }
            }
            let newest = self.referee.meter.newest.gpus.as_ref();
            let memory = newest.and_then(|gpus| gpus.data.as_ref().ok()?[card].memory.into_value());
            if memory.is_some_and(|memory| {
                memory.dedicated_total >= GIB
                    && memory.dedicated as f64 >= 0.95 * memory.dedicated_total as f64
            }) {
                signs.push(V::GpuMemory);
            }
        }
    }

    pub(super) fn startup(&self, second: u64, signs: &mut Vec<V>) {
        let world = self.referee.meter.world();
        let disk = self.measured.disks[0];
        let busy =
            self.load >= 0.7 || (disk.active >= 0.8 && disk.latency_ms >= self.slow(0) / 2.0);
        if world.pc.signed_in_s + second > 300 || !busy {
            return;
        }
        let mut shares = vec![0.0; world.units.len()];
        for process in &world.processes {
            if process.id.start > world.signed_in {
                shares[process.unit] = self.by_unit[process.unit].processor;
            }
        }
        shares.retain(|share| *share >= 0.01);
        if shares.len() >= 3 && shares.iter().sum::<f64>() >= 0.5 * self.load {
            signs.push(V::StartupBusy);
        }
    }

    pub(super) fn space(&self, signs: &mut Vec<V>) {
        let space = self.referee.meter.newest.space.as_ref().unwrap();
        for volume in space.data.as_ref().unwrap() {
            let (free, total) = (
                *volume.free.value().unwrap(),
                *volume.total.value().unwrap(),
            );
            if free < GIB {
                signs.push(V::SpaceCritical);
            } else if free
                < (5 * GIB)
                    .min(total / 10)
                    .max((total / 100 * 3).min(20 * GIB))
            {
                signs.push(V::SpaceLow);
            }
        }
    }

    pub(super) fn values(&self, second: u64) -> String {
        let name = |unit: usize| &*self.referee.meter.world().units[unit].name;
        let mut text = format!(
            "{second} s: load {:.0} %, {} MiB free, {:.0} % promised, paging {:.2}",
            self.load * 100.0,
            self.measured.available / MIB,
            self.measured.promised * 100.0,
            self.paging,
        );
        for disk in &self.measured.disks {
            let _ = write!(
                text,
                ", disk {:.0} % {:.1} ms {:.1} MB",
                disk.active * 100.0,
                disk.latency_ms,
                disk.bytes / 1e6
            );
        }
        let _ = write!(
            text,
            ", net {:.0}/{:.0} %",
            self.measured.received * 100.0,
            self.measured.sent * 100.0
        );
        let mut order: Vec<usize> = (0..self.by_unit.len()).collect();
        order.sort_by(|a, b| {
            self.by_unit[*b]
                .processor
                .total_cmp(&self.by_unit[*a].processor)
        });
        for unit in &order[..3] {
            let share = self.by_unit[*unit].processor * 100.0;
            let _ = write!(text, ", {} {share:.0} %", name(*unit));
        }
        text
    }
}
