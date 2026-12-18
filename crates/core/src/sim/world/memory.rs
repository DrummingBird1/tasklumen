//! Where the memory is. All parts together are always exactly what is installed.

use super::{Counter, Process, Want, World};
use crate::{
    model::ProcClass,
    sim::pc::{GIB, MIB},
};

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::sim) struct Memory {
    /// What programs can have at once: `standby` and `free`.
    pub(in crate::sim) available: u64,
    pub(in crate::sim) standby: u64,
    pub(in crate::sim) modified: u64,
    pub(in crate::sim) free: u64,
    pub(in crate::sim) paged_pool: u64,
    pub(in crate::sim) nonpaged_pool: u64,
    /// Windows itself and its drivers.
    pub(in crate::sim) system: u64,
    /// Files and libraries that several programs use.
    pub(in crate::sim) shared: u64,
    pub(in crate::sim) promised: u64,
    pub(in crate::sim) limit: u64,
    pub(in crate::sim) page_reads: Counter,
    pub(in crate::sim) pages_read: Counter,
    pub(in crate::sim) pages_written: Counter,
}

/// One access to the page file brings this many pages.
pub(super) const CLUSTER: f64 = 4.0;

impl Memory {
    pub(super) fn look_back(&mut self, up_s: f64) {
        self.page_reads = Counter::from((up_s * 6.0) as u64 + 9_000);
        self.pages_read = Counter::from((up_s * 24.0) as u64 + 80_000);
        self.pages_written = Counter::from((up_s * 3.0) as u64);
    }

    pub(super) fn stand_still(&mut self) {
        self.page_reads.next(0);
        self.pages_read.next(0);
        self.pages_written.next(0);
    }
}

impl World {
    pub(super) fn fill_memory(&mut self, wants: &[Want]) {
        let total = self.pc.memory;
        let second = self.second;
        let noise = self.noise.named("memory");
        for process in &mut self.processes {
            let started = self.units[process.unit].started;
            // A program needs a few seconds until it has loaded everything.
            let loaded = started.map_or(1.0, |at| ((second - at + 2) as f64 / 8.0).min(1.0));
            let mood = 0.94 + 0.12 * process.noise.drift(second, 120);
            process.private = (process.usual as f64 * mood * loaded) as u64;
            process.commit = process.private + process.private / 5 + 3 * MIB;
            let mood = process.noise.of(9).drift(second, 60);
            process.threads = process.usual_threads + (mood * 3.0) as u32;
            process.handles = (f64::from(process.usual_handles) * (0.96 + 0.09 * mood)) as u32;
        }
        for (unit, want) in wants.iter().enumerate() {
            let has: u64 = self.of_unit(unit).map(|process| process.private).sum();
            let more = want.holds.map_or(0, |holds| holds.saturating_sub(has)) + want.grown;
            self.give(unit, more);
        }

        let gib = total as f64 / GIB as f64;
        let mib = |amount: f64| (amount * MIB as f64) as u64;
        let mood = noise.drift(second, 300);
        self.memory.paged_pool = mib((150.0 + 11.0 * gib.min(32.0)) * (0.97 + 0.06 * mood));
        self.memory.nonpaged_pool = mib((90.0 + 9.0 * gib.min(32.0)) * (0.98 + 0.04 * mood));
        self.memory.system = mib(70.0 + 8.0 * gib);
        self.memory.shared = mib((110.0 + 48.0 * gib.min(16.0)) * (0.96 + 0.08 * mood));
        let modified = 0.002 + 0.006 * noise.of(1).drift(second, 40);
        self.memory.modified = (total as f64 * modified) as u64;

        // Somebody fills the memory until only so much is left.
        for (unit, want) in wants.iter().enumerate() {
            if let Some(left) = want.leaves_free {
                let more = total.saturating_sub(self.occupied() + left);
                self.give(unit, more);
            }
        }
        if let Some(left) = self.now.filled_up_to {
            self.everybody_grows(total.saturating_sub(self.occupied() + left));
        }
        self.promise(wants);
        self.make_room();

        let available = total - self.occupied();
        let free = 0.03 + 0.12 * noise.of(2).drift(second, 50);
        self.memory.available = available;
        self.memory.free = (available as f64 * free) as u64;
        self.memory.standby = available - self.memory.free;
        for process in &mut self.processes {
            process.shared = if process.class == ProcClass::Program {
                6 * MIB + process.usual / 5
            } else {
                0
            };
            process.peak = process.peak.max(process.private + process.shared);
        }
        self.page(available);
    }

    /// Everything that is not available.
    pub(in crate::sim) fn occupied(&self) -> u64 {
        let private: u64 = self.processes.iter().map(|process| process.private).sum();
        let memory = &self.memory;
        private
            + memory.paged_pool
            + memory.nonpaged_pool
            + memory.system
            + memory.shared
            + memory.modified
    }

    /// More memory for those of the unit that do its hard work.
    fn give(&mut self, unit: usize, more: u64) {
        let works = |process: &&mut Process| process.unit == unit && process.works;
        let workers = self.processes.iter_mut().filter(works).count() as u64;
        if more == 0 || workers == 0 {
            return;
        }
        for process in self.processes.iter_mut().filter(works) {
            process.private += more / workers;
            process.commit += more / workers;
        }
    }

    /// Every app takes more, each as much as it is big.
    fn everybody_grows(&mut self, more: u64) {
        let units = &self.units;
        let is_app = |process: &&mut Process| units[process.unit].app.is_some();
        let all: u64 = self
            .processes
            .iter_mut()
            .filter(is_app)
            .map(|process| process.private)
            .sum();
        for process in self.processes.iter_mut().filter(is_app) {
            let part = u128::from(more) * u128::from(process.private) / u128::from(all.max(1));
            process.private += part as u64;
            process.commit += part as u64;
        }
    }

    /// What Windows has promised to everybody, and how much it can.
    fn promise(&mut self, wants: &[Want]) {
        let own = self.memory.paged_pool + self.memory.nonpaged_pool + self.memory.system;
        let sum = |world: &Self| {
            let processes = world.processes.iter().map(|process| process.commit);
            own + processes.sum::<u64>()
        };
        self.memory.limit = self.pc.memory + self.pc.page_file;
        for (unit, want) in wants.iter().enumerate() {
            let Some(share) = want.promised else {
                continue;
            };
            let goal = (self.memory.limit as f64 * share) as u64;
            let more = goal.saturating_sub(sum(self));
            let worker = |process: &&mut Process| process.unit == unit && process.works;
            if let Some(process) = self.processes.iter_mut().find(worker) {
                process.commit += more;
            }
        }
        self.memory.promised = sum(self);
        // Windows makes the page file bigger in time.
        let needed = self.memory.promised + self.memory.promised / 40;
        self.memory.limit = self.memory.limit.max(needed);
    }

    /// When everybody together wants more than there is, everybody has to give something back.
    fn make_room(&mut self) {
        let least = (self.pc.memory / 64).min(256 * MIB);
        let over = (self.occupied() + least).saturating_sub(self.pc.memory);
        if over == 0 {
            return;
        }
        let all: u64 = self.processes.iter().map(|process| process.private).sum();
        for process in &mut self.processes {
            let part = u128::from(over) * u128::from(process.private) / u128::from(all.max(1));
            process.private -= (part as u64 + 1).min(process.private);
        }
    }

    /// So many pages come back each second, on average.
    fn usual_pages(&self) -> f64 {
        if self.windows_lies_on_hard_disk() {
            2.5
        } else {
            20.0
        }
    }

    /// With so many accesses to the disk.
    pub(in crate::sim) fn usual_page_reads(&self) -> f64 {
        self.usual_pages() / CLUSTER
    }

    /// What comes back from the page file, and what goes there.
    fn page(&mut self, available: u64) {
        let mood = self.noise.named("paging").drift(self.second, 6);
        let usual = 2.0 * mood * self.usual_pages();
        let read = self
            .now
            .paging
            .map_or(usual, |pages| pages * (0.96 + 0.08 * mood));
        let written = if available < self.pc.memory / 8 {
            read * 0.35
        } else {
            0.0
        };
        let reads = (read / CLUSTER) as u64;
        self.memory.page_reads.next(reads);
        self.memory.pages_read.next(read as u64);
        self.memory.pages_written.next(written as u64);
        let all: u64 = self.processes.iter().map(|process| process.private).sum();
        for process in &mut self.processes {
            let part = process.private as f64 / all.max(1) as f64;
            process.hard_faults.next((reads as f64 * part) as u64);
            let ticks = (process.user.step() + process.kernel.step()) as f64;
            process.faults.next((ticks / 26_000.0) as u64);
        }
    }
}
