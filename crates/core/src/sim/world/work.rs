//! What every unit wants to do in one second: as on any other day, and because a scenario says so.

use super::{Act, Doing, Unit, World};
use crate::sim::{
    catalog::{App, TASKLUMEN},
    noise::rhythm,
};

/// How often a program has something to do all of a sudden, as `Noise::burst` takes it.
pub(super) const BURSTS: (u64, f64) = (24, 0.16);

/// For each byte that a program receives on a usual day, it sends so many.
pub(super) const SENT: f64 = 0.12;

/// What a unit does in one second.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Want {
    /// Processors, on a usual day.
    pub(super) load: f64,
    /// Processors, because a scenario says so.
    pub(super) extra: f64,
    pub(super) low: bool,
    pub(super) one_thread: bool,
    pub(super) holds: Option<u64>,
    pub(super) leaves_free: Option<u64>,
    pub(super) promised: Option<f64>,
    pub(super) grown: u64,
    /// Bytes.
    pub(super) cached: f64,
    pub(super) loopback: f64,
    pub(super) received: f64,
    pub(super) sent: f64,
    /// Share of the connection.
    pub(super) receives: f64,
    pub(super) sends: f64,
    /// Everything that the others send and receive goes through it.
    pub(super) carries: bool,
}

/// What somebody reads from and writes to a disk in one second, in bytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Transfer {
    pub(super) unit: usize,
    pub(super) disk: usize,
    pub(super) read: f64,
    pub(super) write: f64,
    /// A scenario says so. Otherwise it makes room for what matters.
    pub(super) meant: bool,
}

impl World {
    pub(super) fn usual_load(&self, place: usize) -> Want {
        let unit = &self.units[place];
        let habit = unit.habit;
        let second = self.second;
        let busy = self.busy(unit);
        let mood = 0.5 + unit.noise.drift(second, 45);
        let burst = unit.noise.named("burst").burst(second, BURSTS.0, BURSTS.1);
        let mut load = f64::from(habit.load) * mood + f64::from(habit.burst) * burst;
        let mut received = f64::from(habit.net) * unit.noise.named("net").drift(second, 9) * 2.0;
        if self.now.front == Some(place) {
            load *= 1.6;
        }
        if unit.sleeps && self.now.front != Some(place) {
            (load, received) = (0.0, 0.0);
        }
        load += 1000.0 * self.start_work(unit);
        Want {
            load: load * busy / 1000.0,
            received: received * busy * 1024.0,
            sent: received * busy * 1024.0 * SENT,
            ..Want::default()
        }
    }

    /// How much it has to do, compared with the busiest hour of a usual day.
    pub(super) fn busy(&self, unit: &Unit) -> f64 {
        let day = day_of(unit.app.is_none(), self.start + self.second as i64);
        day * self.pc.everyday * if unit.session > 1 { 0.1 } else { 1.0 }
    }

    /// A program that has just started loads its parts. 0 to 1.
    pub(super) fn start_work(&self, unit: &Unit) -> f64 {
        let Some(age) = unit.started.map(|started| self.second - started) else {
            return 0.0;
        };
        let long = if self.windows_lies_on_hard_disk() {
            14
        } else {
            4
        };
        if age < long {
            unit.noise.between(age, 0.7, 1.0)
        } else {
            0.0
        }
    }

    /// However many apps are open, on a usual day a PC has time left. In processors.
    pub(super) fn usual_load_at_most(&self) -> f64 {
        0.24 * f64::from(self.pc.logical)
    }

    pub(super) fn keep_it_usual(&self, wants: &mut [Want]) {
        let wanted: f64 = wants.iter().map(|want| want.load).sum();
        let starting = self
            .units
            .iter()
            .filter(|unit| self.start_work(unit) > 0.0)
            .count();
        let most = if starting >= 3 {
            0.95 * f64::from(self.pc.logical)
        } else {
            self.usual_load_at_most()
        };
        if wanted > most {
            for want in wants {
                want.load *= most / wanted;
            }
        }
    }

    pub(super) fn follow_the_scenario(&self, wants: &mut [Want], transfers: &mut Vec<Transfer>) {
        let processors = f64::from(self.pc.logical);
        for step in &self.steps {
            let Act::Does(who, doing) = step.deed.0 else {
                continue;
            };
            let Some(unit) = self.unit_of(who) else {
                continue;
            };
            if let Doing::Grows { bytes, jumps } = doing {
                // What it has taken it keeps, also after the step has ended.
                let long = self.second.min(step.seconds.end);
                let long = long.saturating_sub(step.seconds.start);
                let ten_minutes = if jumps {
                    (long / 600) as f64
                } else {
                    long as f64 / 600.0
                };
                wants[unit].grown += (bytes as f64 * ten_minutes) as u64;
            }
            if !step.seconds.contains(&self.second) {
                continue;
            }
            let want = &mut wants[unit];
            // Hard work is never quite even.
            let wobble = 0.97 + 0.06 * self.units[unit].noise.drift(self.second, 5);
            match doing {
                Doing::Processor { share, low } => {
                    want.extra += share * wobble * processors;
                    want.low |= low;
                }
                Doing::OneThread => {
                    want.extra += 1.0;
                    want.one_thread = true;
                }
                Doing::Holds(bytes) => want.holds = Some(bytes),
                Doing::LeavesFree(bytes) => want.leaves_free = Some(bytes),
                Doing::Promised(share) => want.promised = Some(share),
                Doing::Disk { drive, read, write } => {
                    if let Some(disk) = self.pc.disk_of(drive) {
                        transfers.push(Transfer {
                            unit,
                            disk,
                            read: read * wobble,
                            write: write * wobble,
                            meant: true,
                        });
                    }
                }
                Doing::Cached(bytes) => want.cached += bytes * wobble,
                Doing::Loopback(bytes) => want.loopback += bytes * wobble,
                Doing::Carries => want.carries = true,
                Doing::Network { receive, send } => {
                    want.receives += receive;
                    want.sends += send;
                }
                _ => {}
            }
        }
    }
}

impl Unit {
    /// It is one of the windows between which the user goes back and forth.
    pub(super) fn has_windows(&self) -> bool {
        let usual = |app: &App| !app.windows.is_empty() && !app.sleeps && app.name != TASKLUMEN;
        !self.gone && self.app.is_some_and(usual)
    }
}

/// The share of the busiest hour at this moment. Windows works at night too, people do not.
pub(in crate::sim) fn day_of(windows: bool, unix_s: i64) -> f64 {
    if windows {
        0.6 + 0.4 * rhythm(unix_s)
    } else {
        rhythm(unix_s)
    }
}
