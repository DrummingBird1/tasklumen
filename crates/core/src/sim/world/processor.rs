//! Who gets the processors, and what each of them did.

use super::{Counter, TICKS_PER_S, Want, World};

/// One processor. As on a real PC, the time inside Windows includes the time without work, and that
/// of drivers.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::sim) struct Lp {
    pub(in crate::sim) idle: Counter,
    pub(in crate::sim) kernel: Counter,
    pub(in crate::sim) user: Counter,
    pub(in crate::sim) dpc: Counter,
    pub(in crate::sim) interrupt: Counter,
}

impl Lp {
    /// What they did in `up` ticks since Windows started, if all processes together used this much.
    pub(super) fn since_boot(count: u32, up: u64, user: u64, kernel: u64) -> Vec<Self> {
        let count = u64::from(count);
        // A part of it was done by programs that have ended.
        let user = (user / count * 5 / 4).min(up / 3);
        let busy = (kernel / count * 5 / 4).min(up / 3);
        let lost = up / 300;
        let lp = Self {
            idle: Counter::from(up - user - busy - lost),
            kernel: Counter::from(up - user),
            user: Counter::from(user),
            dpc: Counter::from(lost * 2 / 3),
            interrupt: Counter::from(lost / 3),
        };
        vec![lp; count as usize]
    }

    pub(super) fn stand_still(&mut self) {
        for counter in [
            &mut self.idle,
            &mut self.kernel,
            &mut self.user,
            &mut self.dpc,
            &mut self.interrupt,
        ] {
            counter.next(0);
        }
    }
}

/// What one process gets, in processors.
#[derive(Clone, Copy, Default)]
struct Share {
    usual: f64,
    extra: f64,
    /// Processors that its busiest thread keeps busy.
    thread: f64,
}

impl World {
    pub(super) fn run_processors(&mut self, wants: &[Want]) {
        let count = self.pc.logical as usize;
        let lost = self.lost_to_drivers(count);
        let free: Vec<u64> = lost
            .iter()
            .map(|(dpc, interrupt)| TICKS_PER_S - dpc - interrupt)
            .collect();
        let all_free: u64 = free.iter().sum();
        let shares = self.share_out(wants, all_free as f64 / TICKS_PER_S as f64);

        let second = self.second;
        let noise = self.noise.named("hot threads");
        let (mut user, mut kernel) = (0, 0);
        let mut hot = Vec::new();
        for (process, share) in self.processes.iter_mut().zip(&shares) {
            let ticks = ((share.usual + share.extra) * TICKS_PER_S as f64) as u64;
            // Hard work is done by the program itself and not by Windows.
            let inside = share.usual * process.kernel_share() + share.extra * 0.06;
            let inside = ((inside * TICKS_PER_S as f64) as u64).min(ticks);
            process.user.next(ticks - inside);
            process.kernel.next(inside);
            let thread = ((share.thread * TICKS_PER_S as f64) as u64).min(ticks);
            process.thread.next(thread);
            process.low = wants[process.unit].low;
            user += ticks - inside;
            kernel += inside;
            if thread > TICKS_PER_S / 2 {
                // Windows moves a busy thread to another processor now and then.
                let place = noise.of(process.id.pid.into()).number(second / 7);
                hot.push((place as usize % count, thread));
            }
        }

        let busy = self.spread(user + kernel, &free, &hot);
        let (mut seen, mut given) = (0_u128, 0_u64);
        let all = u128::from((user + kernel).max(1));
        let mut idle_sum = 0;
        for ((lp, busy), (dpc, interrupt)) in self.lps.iter_mut().zip(busy).zip(lost) {
            // Rounded so that all processors together have exactly the time of all processes.
            seen += u128::from(busy);
            let until_here = (seen * u128::from(user) / all) as u64;
            let in_user = until_here - given;
            given = until_here;
            let idle = TICKS_PER_S - dpc - interrupt - busy;
            lp.idle.next(idle);
            lp.user.next(in_user);
            lp.kernel.next(TICKS_PER_S - in_user);
            lp.dpc.next(dpc);
            lp.interrupt.next(interrupt);
            idle_sum += idle;
        }

        let whole = (count as u64 * TICKS_PER_S) as f64;
        self.load = 1.0 - idle_sum as f64 / whole;
        // With much to do for all of them, processors cannot run as far above their usual speed.
        let pace = 1.34 - 0.26 * self.load;
        self.pace = self.now.limit.map_or(pace, |(limit, _)| pace.min(limit));
        let per_tick = f64::from(self.pc.mhz) * self.pace / 10.0;
        self.idle_cycles.next((idle_sum as f64 * per_tick) as u64);
        for process in &mut self.processes {
            let ticks = process.user.step() + process.kernel.step();
            process.cycles.next((ticks as f64 * per_tick) as u64);
        }
    }

    /// Time of each processor for the work of drivers.
    fn lost_to_drivers(&self, count: usize) -> Vec<(u64, u64)> {
        let noise = self.noise.named("drivers");
        let second = self.second;
        (0..count)
            .map(|lp| {
                let own = noise.of(lp as u64);
                let first = if lp == 0 { 2.5 } else { 1.0 };
                let usual = (0.001 + 0.004 * own.drift(second, 4)) * first;
                let wobble = 0.96 + 0.08 * own.drift(second, 3);
                let everywhere = self.now.interrupts.unwrap_or_default() * wobble;
                let here = if lp == 1 % count {
                    self.now.interrupts_on_one * wobble
                } else {
                    0.0
                };
                let share = (usual + everywhere.max(here)).min(0.995);
                let ticks = (share * TICKS_PER_S as f64) as u64;
                (ticks * 7 / 10, ticks * 3 / 10)
            })
            .collect()
    }

    /// Everybody gets a little before somebody gets a lot, and who asks for what nobody else wants
    /// comes last.
    fn share_out(&self, wants: &[Want], processors: f64) -> Vec<Share> {
        let mut weights = vec![0.0; wants.len()];
        let mut workers = vec![0.0; wants.len()];
        for process in self.processes.iter().filter(|process| !process.suspended) {
            weights[process.unit] += process.weight;
            workers[process.unit] += f64::from(u8::from(process.works));
        }
        let mut shares = vec![Share::default(); self.processes.len()];
        let mut left = processors * 0.9999;

        let each = |process: &super::Process| {
            let weight: f64 = weights[process.unit];
            if process.suspended || weight == 0.0 {
                0.0
            } else {
                wants[process.unit].load * process.weight / weight
            }
        };
        let wanted: f64 = self.processes.iter().map(each).sum();
        let part = (left / wanted.max(1e-9)).min(1.0);
        for (process, share) in self.processes.iter().zip(&mut shares) {
            share.usual = each(process) * part;
            share.thread = (share.usual * 0.6).min(1.0);
        }
        left -= wanted * part;

        for low in [false, true] {
            let each = |process: &super::Process| {
                let want = wants[process.unit];
                if !process.works || process.suspended || want.low != low {
                    0.0
                } else {
                    want.extra / workers[process.unit]
                }
            };
            let wanted: f64 = self.processes.iter().map(each).sum();
            let part = (left / wanted.max(1e-9)).clamp(0.0, 1.0);
            for (process, share) in self.processes.iter().zip(&mut shares) {
                let extra = each(process) * part;
                if extra > 0.0 {
                    share.extra = extra;
                    let threads = if wants[process.unit].one_thread {
                        1.0
                    } else {
                        f64::from(self.pc.logical.min(process.threads))
                    };
                    share.thread = (share.thread + extra / threads).min(1.0);
                }
            }
            left -= wanted * part;
        }
        shares
    }

    /// Spreads the work over the processors. `hot` are threads that stay on one of them.
    fn spread(&self, busy: u64, free: &[u64], hot: &[(usize, u64)]) -> Vec<u64> {
        let mut done = vec![0; free.len()];
        let mut left = busy;
        for (lp, ticks) in hot {
            let here = (*ticks).min(free[*lp] - done[*lp]).min(left);
            done[*lp] += here;
            left -= here;
        }
        // Some processors get more than others, and that changes slowly.
        let noise = self.noise.named("spread");
        let weight = |lp: usize| {
            let own = noise.of(lp as u64).drift(self.second, 11);
            // The fast cores come first.
            let fast = lp < free.len() - self.pc.efficiency_cores as usize;
            (0.35 + own) * if fast { 1.4 } else { 1.0 }
        };
        let all: f64 = (0..free.len()).map(weight).sum();
        let share = left as f64 / all;
        for lp in 0..free.len() {
            let here = ((share * weight(lp)) as u64)
                .min(free[lp] - done[lp])
                .min(left);
            done[lp] += here;
            left -= here;
        }
        // What did not fit goes where there is room.
        let room: u64 = free.iter().zip(&done).map(|(free, done)| free - done).sum();
        let rest = left;
        for lp in 0..free.len() {
            let room_here = free[lp] - done[lp];
            let here = (u128::from(rest) * u128::from(room_here) / u128::from(room.max(1))) as u64;
            let here = here.min(left);
            done[lp] += here;
            left -= here;
        }
        for lp in 0..free.len() {
            let here = left.min(free[lp] - done[lp]);
            done[lp] += here;
            left -= here;
        }
        done
    }
}
