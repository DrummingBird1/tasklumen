//! What was measured in one bucket: the whole PC, and the apps that used the most.

use super::columns::{AppColumn, Column, Join, Opt};
use crate::{
    history::{AppMeans, Bucket, Metric, TIERS, TimeRange},
    model::{AppKey, AppKind},
};
use std::{collections::BTreeMap, sync::Arc};

/// An app as the history knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub key: AppKey,
    pub name: Arc<str>,
    pub publisher: Option<Arc<str>>,
    pub kind: AppKind,
}

impl App {
    /// What stands for all apps without a row of their own. No program file can have this name.
    pub fn others() -> Self {
        Self {
            key: AppKey::of_program(None, "*"),
            name: "".into(),
            publisher: None,
            kind: AppKind::Others,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppRow {
    /// `None`: all apps that have no row of their own.
    pub app: Option<Arc<App>>,
    pub values: [Opt; AppColumn::COUNT],
}

impl AppRow {
    pub fn new(app: Option<Arc<App>>) -> Self {
        Self {
            app,
            values: [Opt::MISSING; AppColumn::COUNT],
        }
    }

    pub fn get(&self, column: AppColumn) -> Option<f32> {
        self.values[column as usize].get()
    }

    pub fn set(&mut self, column: AppColumn, value: Option<f32>) {
        self.values[column as usize] = value.into();
    }

    fn key(&self) -> Option<&AppKey> {
        self.app.as_ref().map(|app| &app.key)
    }

    /// Both ran at the same time, so what they used is added.
    fn add(&mut self, other: &Self) {
        for column in AppColumn::ALL {
            let both = match (self.get(*column), other.get(*column)) {
                (Some(one), Some(other)) if column.join() == Join::Highest => one.max(other),
                (Some(one), Some(other)) => one + other,
                (None, Some(one)) | (Some(one), None) => one,
                (None, None) => continue,
            };
            self.set(*column, Some(both));
        }
    }
}

/// One bucket of one tier, or a part of it: a restart of the program or a clock that was set back
/// gives a second part for the same time.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The length of the bucket, which says to which tier it belongs.
    pub step_s: u32,
    /// When the bucket begins, in seconds since 1970, UTC.
    pub t: i64,
    /// For how long something was measured.
    pub cov_ms: u32,
    pub values: [Opt; Column::COUNT],
    /// For how long the apps were measured.
    pub apps_cov_ms: u32,
    /// If the apps were measured, one of the rows has no app and stands for all others, so the rows
    /// together are the whole.
    pub apps: Vec<AppRow>,
}

impl Part {
    pub fn new(step_s: u32, t: i64) -> Self {
        Self {
            step_s,
            t,
            cov_ms: 0,
            values: [Opt::MISSING; Column::COUNT],
            apps_cov_ms: 0,
            apps: Vec::new(),
        }
    }

    /// The first second after it.
    pub fn end(&self) -> i64 {
        self.t.saturating_add(self.step_s.into())
    }

    pub fn touches(&self, range: TimeRange) -> bool {
        self.t < range.end && self.end() > range.start
    }

    pub fn get(&self, column: Column) -> Option<f32> {
        self.values[column as usize].get()
    }

    pub fn set(&mut self, column: Column, value: Option<f32>) {
        self.values[column as usize] = value.into();
    }

    pub fn cov_s(&self) -> u32 {
        self.whole_seconds(self.cov_ms)
    }

    pub fn apps_cov_s(&self) -> u32 {
        self.whole_seconds(self.apps_cov_ms)
    }

    /// Never 0, because then there would be no bucket.
    fn whole_seconds(&self, ms: u32) -> u32 {
        (ms.saturating_add(500) / 1000).clamp(1, self.step_s.max(1))
    }

    pub fn others(&self) -> Option<&AppRow> {
        self.apps.iter().find(|row| row.app.is_none())
    }

    pub fn row(&self, key: &AppKey) -> Option<&AppRow> {
        self.apps.iter().find(|row| row.key() == Some(key))
    }

    /// Takes the rows of all apps, in any order. Those that used the most stay, the rest is added
    /// to the others. An app counts by the largest of its shares: of the processor time, the
    /// memory, the data and the graphics work of all apps together.
    pub fn set_apps(&mut self, rows: Vec<AppRow>) {
        const RANKED: [AppColumn; 4] = [
            AppColumn::Cpu,
            AppColumn::Memory,
            AppColumn::Io,
            AppColumn::Gpu,
        ];
        let sums = RANKED.map(|column| {
            let values = rows.iter().filter_map(|row| row.get(column));
            (column, values.map(f64::from).sum::<f64>())
        });
        let largest_share = |row: &AppRow| {
            let shares = sums.iter().filter(|(_, sum)| *sum > 0.);
            shares
                .filter_map(|(column, sum)| Some(f64::from(row.get(*column)?) / sum))
                .fold(0., f64::max)
        };

        let (mut own, rest): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|row| (largest_share(&row), row))
            .partition(|(_, row)| row.app.is_some());
        own.sort_by(|(one_share, one), (other_share, other)| {
            let largest_first = other_share.total_cmp(one_share);
            largest_first.then_with(|| one.key().cmp(&other.key()))
        });
        let top = self.top().min(own.len());
        let mut others = AppRow::new(None);
        for (_, row) in own.drain(top..).chain(rest) {
            others.add(&row);
        }
        self.apps = own.into_iter().map(|(_, row)| row).collect();
        self.apps.push(others);
    }

    fn top(&self) -> usize {
        let tier = TIERS.iter().find(|tier| tier.step_s == self.step_s);
        tier.map_or(0, |tier| tier.apps)
    }

    /// Adds the rows of these apps to the others.
    pub fn leave_out(&mut self, hidden: impl Fn(&AppKey) -> bool) {
        if !self.apps.iter().any(|row| row.key().is_some_and(&hidden)) {
            return;
        }
        let mut rows = std::mem::take(&mut self.apps);
        for row in &mut rows {
            if row.key().is_some_and(&hidden) {
                row.app = None;
            }
        }
        self.set_apps(rows);
    }

    /// Joins two parts of the same bucket. `later` was recorded later.
    ///
    /// Means count by the time of their part. An app that has a row in only one part used little in
    /// the other: that is inside its others, so here it counts as 0.
    pub fn merge(&self, later: &Self) -> Self {
        let mut both = Self::new(self.step_s, self.t);
        let times = (f64::from(self.cov_ms), f64::from(later.cov_ms));
        for column in Column::ALL {
            let weights = if column.join() == Join::PerTransfer {
                let ops = |part: &Self| f64::from(part.get(Column::DiskOps).unwrap_or(0.));
                (times.0 * ops(self), times.1 * ops(later))
            } else {
                times
            };
            let values = (self.get(*column), later.get(*column));
            both.set(*column, join(column.join(), values, weights));
        }

        let mut rows: BTreeMap<Option<&AppKey>, [Option<&AppRow>; 2]> = BTreeMap::new();
        for (place, part) in [self, later].into_iter().enumerate() {
            for row in &part.apps {
                rows.entry(row.key()).or_default()[place] = Some(row);
            }
        }
        let others = [self.others(), later.others()];
        let times = (self.apps_cov_ms.into(), later.apps_cov_ms.into());
        let joined = rows.into_values().map(|rows| {
            // The newer name counts.
            let [earlier, later] = rows;
            let mut both = AppRow::new(later.or(earlier).and_then(|row| row.app.clone()));
            for column in AppColumn::ALL {
                let value = |place: usize| match rows[place] {
                    Some(row) => row.get(*column),
                    None => others[place].and_then(|row| row.get(*column)).map(|_| 0.),
                };
                both.set(*column, join(column.join(), (value(0), value(1)), times));
            }
            both
        });
        let joined: Vec<_> = joined.collect();
        if !joined.is_empty() {
            both.set_apps(joined);
        }

        // Only now, so that the weights above are right.
        let longest = self.step_s.saturating_mul(1000);
        both.cov_ms = self.cov_ms.saturating_add(later.cov_ms).min(longest);
        both.apps_cov_ms = self.apps_cov_ms.saturating_add(later.apps_cov_ms);
        both.apps_cov_ms = both.apps_cov_ms.min(longest);
        both
    }

    /// The form in which others see it.
    pub fn bucket(&self) -> Bucket {
        let value = |metric: &Metric| Some((*metric, self.get(Column::of(*metric))?));
        Bucket {
            t: self.t,
            cov_s: self.cov_s(),
            values: Metric::ALL.iter().filter_map(value).collect(),
        }
    }

    /// The other way round, for a past that somebody made up. It has no highest values.
    pub fn of_past(step_s: u32, bucket: &Bucket, apps: &[AppMeans]) -> Self {
        let mut part = Self::new(step_s, bucket.t);
        part.cov_ms = bucket.cov_s.min(step_s).saturating_mul(1000);
        for (metric, value) in &bucket.values {
            part.set(Column::of(*metric), Some(*value));
        }
        if !apps.is_empty() {
            part.apps_cov_ms = part.cov_ms;
            let row = |means: &AppMeans| {
                let (key, name) = (means.key.clone(), means.name.clone());
                let mut row = Self::app_row(key, name, None, means.kind);
                for (resource, value) in &means.values {
                    row.set(AppColumn::of(*resource), Some(*value));
                }
                row
            };
            part.set_apps(apps.iter().map(row).collect());
        }
        part
    }
}

/// For the store with a file. It reaches these types only through the parts.
impl Part {
    pub const COLUMNS: &[Column] = Column::ALL;
    pub const APP_COLUMNS: &[AppColumn] = AppColumn::ALL;

    /// A row without values. The kind [`AppKind::Others`] stands for all apps that have no row of
    /// their own.
    pub fn app_row(
        key: AppKey,
        name: Arc<str>,
        publisher: Option<Arc<str>>,
        kind: AppKind,
    ) -> AppRow {
        let app = (kind != AppKind::Others).then_some(App {
            key,
            name,
            publisher,
            kind,
        });
        AppRow::new(app.map(Arc::new))
    }
}

/// The rows of its apps.
impl IntoIterator for Part {
    type Item = AppRow;
    type IntoIter = std::vec::IntoIter<AppRow>;

    fn into_iter(self) -> Self::IntoIter {
        self.apps.into_iter()
    }
}

/// If one side has no value, the other one stays.
fn join(how: Join, values: (Option<f32>, Option<f32>), weights: (f64, f64)) -> Option<f32> {
    let (one, other) = match values {
        (Some(one), Some(other)) => (one, other),
        (one, other) => return one.or(other),
    };
    Some(match how {
        Join::Mean | Join::PerTransfer => {
            let sum = f64::from(one) * weights.0 + f64::from(other) * weights.1;
            let weight = weights.0 + weights.1;
            if weight > 0. {
                (sum / weight) as f32
            } else {
                one.midpoint(other)
            }
        }
        Join::Highest => one.max(other),
        Join::Newest => other,
        Join::Total => one + other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Arc<App> {
        Arc::new(App {
            key: AppKey::of_program(None, name),
            name: name.into(),
            publisher: None,
            kind: AppKind::App,
        })
    }

    fn row(name: Option<&str>, cpu: Option<f32>) -> AppRow {
        let mut row = AppRow::new(name.map(app));
        row.set(AppColumn::Cpu, cpu);
        row.set(AppColumn::CpuMax, cpu);
        row
    }

    fn part(cov_s: u32, rows: Vec<AppRow>) -> Part {
        let mut part = Part::new(60, 0);
        part.cov_ms = cov_s * 1000;
        part.apps_cov_ms = part.cov_ms;
        part.apps = rows;
        part
    }

    fn cpu(part: &Part, name: Option<&str>) -> Option<f32> {
        let row = match name {
            Some(name) => part.row(&app(name).key),
            None => part.others(),
        };
        row?.get(AppColumn::Cpu)
    }

    #[test]
    fn two_parts_of_a_bucket_keep_the_whole() {
        let first = part(30, vec![row(Some("x"), Some(0.4)), row(None, Some(0.1))]);
        let second = part(30, vec![row(None, Some(0.2))]);
        let both = first.merge(&second);
        assert_eq!(cpu(&both, Some("x")), Some(0.2));
        assert!((cpu(&both, None).unwrap() - 0.15).abs() < 1e-6);
        assert_eq!((both.cov_s(), both.apps_cov_s()), (60, 60));
        // The highest value is not a mean.
        let highest = both.row(&app("x").key).unwrap().get(AppColumn::CpuMax);
        assert_eq!(highest, Some(0.4));
    }

    #[test]
    fn a_part_without_a_measurement_does_not_count_as_zero() {
        let first = part(30, vec![row(Some("x"), Some(0.4)), row(None, Some(0.1))]);
        let blind = part(30, vec![row(None, None)]);
        assert_eq!(cpu(&first.merge(&blind), Some("x")), Some(0.4));
        assert_eq!(cpu(&blind.merge(&first), None), Some(0.1));
        let only_the_pc = part(30, Vec::new());
        assert_eq!(cpu(&first.merge(&only_the_pc), Some("x")), Some(0.4));
    }

    #[test]
    fn each_column_is_joined_in_its_own_way() {
        let filled = |cov_s, value: f32, ops: f32| {
            let mut part = part(cov_s, Vec::new());
            for column in Column::ALL {
                part.set(*column, Some(value));
            }
            part.set(Column::DiskOps, Some(ops));
            part
        };
        let both = filled(10, 0.2, 90.).merge(&filled(30, 0.6, 10.));
        let near = |column, expected: f32| {
            let value = both.get(column).unwrap();
            assert!((value - expected).abs() < 1e-5, "{column:?}: {value}");
        };
        near(Column::Cpu, 0.5);
        near(Column::CpuMax, 0.6);
        near(Column::CpuLimit, 0.5);
        near(Column::Power, 0.6);
        near(Column::Missed, 0.8);
        // 900 transfers with 0.2 and 300 with 0.6.
        near(Column::DiskLatency, 0.3);
        near(Column::DiskOps, 30.);
    }

    #[test]
    fn the_time_never_gets_longer_than_the_bucket() {
        let mut first = part(50, vec![row(None, Some(0.))]);
        first.set(Column::Cpu, Some(1.));
        let mut second = part(50, vec![row(None, Some(0.))]);
        second.set(Column::Cpu, Some(0.));
        let both = first.merge(&second);
        assert_eq!((both.cov_s(), both.apps_cov_s()), (60, 60));
        assert_eq!(both.get(Column::Cpu), Some(0.5));
    }

    #[test]
    fn only_the_largest_apps_keep_a_row_and_nothing_gets_lost() {
        let mut part = Part::new(10, 0);
        let names: Vec<String> = (0..20).map(|number| format!("app{number:02}")).collect();
        let mut rows: Vec<AppRow> = (0..)
            .zip(&names)
            .map(|(number, name)| row(Some(name), Some(number as f32 / 1000.)))
            .collect();
        // It hardly uses the processor, but half of the memory.
        rows[0].set(AppColumn::Memory, Some(5e9));
        rows[1].set(AppColumn::Memory, Some(4e9));
        rows.push(row(None, Some(0.01)));
        part.set_apps(rows);
        assert_eq!(part.apps.len(), 9);
        assert!(part.row(&app("app00").key).is_some());
        assert!(part.row(&app("app19").key).is_some());
        assert!(part.row(&app("app05").key).is_none());
        let sum: f32 = part.apps.iter().filter_map(|r| r.get(AppColumn::Cpu)).sum();
        assert!((sum - 0.2).abs() < 1e-6, "{sum}");
    }

    #[test]
    fn an_app_that_is_left_out_goes_to_the_others() {
        let mut part = part(60, vec![row(Some("x"), Some(0.4)), row(None, Some(0.1))]);
        let x = app("x").key.clone();
        part.leave_out(|key| *key == x);
        assert_eq!(part.apps.len(), 1);
        assert_eq!(cpu(&part, None), Some(0.5));
    }
}
