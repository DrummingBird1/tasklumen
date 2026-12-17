//! A bucket that is still being filled.

use super::{
    apps::{Apps, Usage},
    columns::{AppColumn, Column, Join},
    part::{AppRow, Part},
};
use crate::history::Resource;
use std::collections::BTreeMap;

/// One value of one source.
#[derive(Clone, Copy, Debug)]
pub(super) struct Value {
    pub(super) column: Column,
    pub(super) value: f32,
    /// How much one second of it counts. 0: it was looked at, but there was nothing to measure, such
    /// as the latency of an idle disk.
    pub(super) weight: f32,
}

/// Collects the values of one column.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::history) struct Cell {
    value: f64,
    weight: f64,
    ms: f64,
}

impl Cell {
    /// `weight` is for one millisecond.
    pub(in crate::history) fn add(&mut self, how: Join, value: f32, weight: f32, ms: f64) {
        self.ms += ms;
        let weight = f64::from(weight) * ms;
        if weight <= 0. {
            return;
        }
        let is_first = self.weight == 0.;
        self.weight += weight;
        let value = f64::from(value);
        self.value = match how {
            Join::Mean | Join::PerTransfer => self.value + value * weight,
            Join::Total => self.value + value,
            Join::Highest if !is_first => self.value.max(value),
            Join::Highest | Join::Newest => value,
        };
    }

    pub(in crate::history) fn get(&self, how: Join) -> Option<f32> {
        if self.weight == 0. {
            return None;
        }
        let value = match how {
            Join::Mean | Join::PerTransfer => self.value / self.weight,
            _ => self.value,
        };
        Some(value as f32)
    }
}

const RESOURCES: usize = Resource::ALL.len();

/// What one app used so far.
#[derive(Clone, Debug, Default)]
struct AppSums {
    /// It has a row of its own if it is among those that used the most.
    own: bool,
    /// Each value times the milliseconds that it stands for.
    used: [f64; RESOURCES],
    /// The milliseconds in which the app ran but nobody could measure it.
    unknown: [f64; RESOURCES],
    highest_cpu: f32,
}

#[derive(Clone, Debug)]
pub(super) struct Sums {
    cells: [Cell; Column::COUNT],
    /// For how many milliseconds each resource of the apps was measured.
    measured: [f64; RESOURCES],
    /// By their numbers in [`Apps`].
    apps: BTreeMap<u32, AppSums>,
}

impl Default for Sums {
    fn default() -> Self {
        Self {
            cells: [Cell::default(); Column::COUNT],
            measured: [0.; RESOURCES],
            apps: BTreeMap::new(),
        }
    }
}

impl Sums {
    pub(super) fn add(&mut self, value: &Value, ms: u32) {
        let cell = &mut self.cells[value.column as usize];
        cell.add(value.column.join(), value.value, value.weight, ms.into());
    }

    /// Adds what the apps used in a time of this length. An app that is not in the list did not run,
    /// and that counts as 0.
    pub(super) fn add_apps(
        &mut self,
        usage: &BTreeMap<u32, Usage>,
        resources: &[Resource],
        ms: u32,
    ) {
        let ms = f64::from(ms);
        for resource in resources.iter().map(|resource| *resource as usize) {
            if usage.values().all(|app| app.values[resource].is_none()) {
                continue;
            }
            self.measured[resource] += ms;
            for (number, app) in usage {
                let sums = self.apps.entry(*number).or_default();
                sums.own |= app.own;
                match app.values[resource] {
                    Some(value) => sums.used[resource] += f64::from(value) * ms,
                    None => sums.unknown[resource] += ms,
                }
                if resource == Resource::Cpu as usize {
                    let cpu = app.values[resource].unwrap_or(0.);
                    sums.highest_cpu = sums.highest_cpu.max(cpu);
                }
            }
        }
    }

    /// From now on this app has no row of its own.
    pub(super) fn leave_out(&mut self, number: u32) {
        if let Some(sums) = self.apps.get_mut(&number) {
            sums.own = false;
        }
    }

    /// The bucket as it is now. `None` if nothing was measured.
    ///
    /// A value that was measured for less than half of the time is left out: it says too little
    /// about the whole bucket.
    pub(super) fn part(&self, step_s: u32, t: i64, apps: &Apps) -> Option<Part> {
        let longest = f64::from(step_s) * 1000.;
        let cov_ms = self.cells.iter().map(|cell| cell.ms).fold(0., f64::max);
        if cov_ms == 0. {
            return None;
        }
        let mut part = Part::new(step_s, t);
        part.cov_ms = cov_ms.min(longest) as u32;
        for column in Column::ALL {
            let cell = &self.cells[*column as usize];
            if cell.ms * 2. >= cov_ms {
                part.set(*column, cell.get(column.join()));
            }
        }

        let apps_cov_ms = self.measured.iter().copied().fold(0., f64::max);
        if apps_cov_ms > 0. {
            part.apps_cov_ms = apps_cov_ms.min(longest) as u32;
            let row = |(number, sums): (&u32, &AppSums)| {
                let app = sums.own.then(|| apps.get(*number)).flatten();
                let mut row = AppRow::new(app.cloned());
                for (resource, measured) in Resource::ALL.iter().zip(self.measured) {
                    let index = *resource as usize;
                    let known = measured - sums.unknown[index];
                    if known > 0. && known * 2. >= apps_cov_ms {
                        let mean = (sums.used[index] / known) as f32;
                        row.set(AppColumn::of(*resource), Some(mean));
                    }
                }
                if row.get(AppColumn::Cpu).is_some() {
                    row.set(AppColumn::CpuMax, Some(sums.highest_cpu));
                }
                row
            };
            // What was measured has a value for the others even if every app has a row of its own.
            let mut others = AppRow::new(None);
            for (resource, measured) in Resource::ALL.iter().zip(self.measured) {
                if measured * 2. >= apps_cov_ms {
                    others.set(AppColumn::of(*resource), Some(0.));
                }
            }
            others.set(AppColumn::CpuMax, others.get(AppColumn::Cpu));
            part.set_apps(self.apps.iter().map(row).chain([others]).collect());
        }
        Some(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mean_counts_by_time_and_a_transfer_by_transfers() {
        let mut mean = Cell::default();
        mean.add(Join::Mean, 1., 1., 100.);
        mean.add(Join::Mean, 0., 1., 300.);
        assert_eq!(mean.get(Join::Mean), Some(0.25));
        let mut latency = Cell::default();
        latency.add(Join::PerTransfer, 0., 0., 1000.);
        assert_eq!(latency.get(Join::PerTransfer), None);
        latency.add(Join::PerTransfer, 10., 900., 1000.);
        latency.add(Join::PerTransfer, 110., 100., 1000.);
        assert_eq!(latency.get(Join::PerTransfer), Some(20.));
    }

    #[test]
    fn a_value_for_less_than_half_of_the_time_is_left_out() {
        let value = |column, value| Value {
            column,
            value,
            weight: 1.,
        };
        let mut sums = Sums::default();
        assert_eq!(sums.part(10, 0, &Apps::default()), None);
        sums.add(&value(Column::Cpu, 0.5), 8000);
        sums.add(&value(Column::Gpu, 0.5), 3999);
        sums.add(&value(Column::Paging, 0.5), 4000);
        let part = sums.part(10, 0, &Apps::default()).unwrap();
        assert_eq!(part.cov_s(), 8);
        assert_eq!(part.get(Column::Cpu), Some(0.5));
        assert_eq!(part.get(Column::Gpu), None);
        assert_eq!(part.get(Column::Paging), Some(0.5));
    }
}
