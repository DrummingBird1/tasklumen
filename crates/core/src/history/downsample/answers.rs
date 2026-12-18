//! The answers of a store. They are made from parts, and it does not matter whether a part was in
//! memory or in a file.

use super::{
    columns::{AppColumn, Column, Join},
    part::{App, Part},
    sums::Cell,
};
use crate::{
    history::{
        AppTotal, AppUse, Bucket, Metric, NetTotal, Resource, Series, TIERS, Tier, TimeRange,
    },
    model::AppKey,
};
use std::{
    borrow::Borrow,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

/// The points of a series. They lie on multiples of the step, so a chart whose range moves on keeps
/// the points that it had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub step_s: u32,
    /// From the first point to the end of the last one.
    pub range: TimeRange,
}

impl Grid {
    /// More than any tier has.
    const MOST_POINTS: u32 = 20_000;

    /// `finest` is the step of the finest data.
    fn new(range: TimeRange, finest: u32, max_points: u32) -> Self {
        // From 1970 to 2106, so that no question gets an endless answer.
        const END: i64 = u32::MAX as i64;
        let start = range.start.clamp(0, END);
        let end = range.end.clamp(start, END);
        let finest = i64::from(finest.max(1));
        let max_points = i64::from(max_points.clamp(1, Self::MOST_POINTS));
        let mut steps = ((end - start) / (finest * max_points)).max(1);
        loop {
            let step = finest * steps;
            let first = start / step;
            let after = if start == end {
                first
            } else {
                (end - 1) / step + 1
            };
            if after - first <= max_points {
                return Self {
                    step_s: u32::try_from(step).unwrap_or(u32::MAX),
                    range: TimeRange {
                        start: first * step,
                        end: after * step,
                    },
                };
            }
            steps += (steps / 64).max(1);
        }
    }
}

/// One value, and the time that it stands for.
struct Point {
    time: TimeRange,
    value: Option<f32>,
    weight: f32,
    cov_ms: u32,
}

impl Part {
    /// The tiers for a question about this time: the finest one that goes back far enough, and then
    /// the coarser ones, for times in which the finer one has nothing.
    pub fn tiers(range: TimeRange, now: i64) -> &'static [Tier] {
        let all: &'static [Tier] = &TIERS;
        let reaches = |tier: &Tier| now.saturating_sub(tier.kept_s.into()) <= range.start;
        let finest = all.iter().position(reaches).unwrap_or(all.len() - 1);
        &all[finest..]
    }

    pub fn grid(range: TimeRange, now: i64, max_points: u32) -> Grid {
        let finest = Self::tiers(range, now).first();
        Grid::new(range, finest.map_or(1, |tier| tier.step_s), max_points)
    }

    /// One value over time. `tiers` has the parts of each of [`Self::tiers`], the oldest first.
    pub fn series<P: Borrow<Self>>(tiers: &[Vec<P>], metric: Metric, grid: Grid) -> Series {
        let column = Column::of(metric);
        let parts = chosen(tiers, |part| part.cov_ms > 0).into_iter();
        let points = parts.map(|part| Point {
            time: part.time(),
            value: part.get(column),
            weight: match column.join() {
                // A file keeps whole numbers, and less than one transfer per second is not none.
                Join::PerTransfer => part.get(Column::DiskOps).unwrap_or(0.).max(0.1),
                _ => 1.,
            },
            cov_ms: part.cov_ms,
        });
        points_on(grid, points, column.join())
    }

    /// The same for one app. Where it has no row it used little, so it counts as 0.
    pub fn app_series<P: Borrow<Self>>(
        tiers: &[Vec<P>],
        app: &AppKey,
        by: Resource,
        grid: Grid,
    ) -> Series {
        let column = AppColumn::of(by);
        let asks_for_others = *app == App::others().key;
        let parts = chosen(tiers, |part| part.apps_cov_ms > 0).into_iter();
        let points = parts.map(|part| {
            let others = part.others();
            let row = if asks_for_others {
                others
            } else {
                part.row(app)
            };
            let value = match row {
                Some(row) => row.get(column),
                None => others.and_then(|row| row.get(column)).map(|_| 0.),
            };
            Point {
                time: part.time(),
                value,
                weight: 1.,
                cov_ms: part.apps_cov_ms,
            }
        });
        points_on(grid, points, column.join())
    }

    /// The apps that used the most, the largest first. The mean is over the whole time in which apps
    /// were measured, so an app that ran for a short time does not win with a high value.
    pub fn top_apps<P: Borrow<Self>>(
        tiers: &[Vec<P>],
        range: TimeRange,
        by: Resource,
        n: u8,
    ) -> Vec<AppUse> {
        let column = AppColumn::of(by);
        let mut measured_ms = 0.;
        let mut used: HashMap<&AppKey, (&Arc<App>, f64)> = HashMap::new();
        for part in chosen(tiers, |part| part.apps_cov_ms > 0) {
            if part.apps.iter().all(|row| row.get(column).is_none()) {
                continue;
            }
            let ms = f64::from(part.apps_cov_ms) * share_inside(part.time(), range);
            measured_ms += ms;
            for row in &part.apps {
                if let (Some(app), Some(value)) = (&row.app, row.get(column)) {
                    let used = used.entry(&app.key).or_insert((app, 0.));
                    // The newer name counts.
                    *used = (app, used.1 + f64::from(value) * ms);
                }
            }
        }
        let mut used: Vec<_> = used.into_values().filter(|(_, used)| *used > 0.).collect();
        used.sort_by(|(one, one_used), (other, other_used)| {
            let largest_first = other_used.total_cmp(one_used);
            largest_first.then_with(|| one.key.cmp(&other.key))
        });
        used.truncate(n.into());
        let uses = used.into_iter().map(|(app, used)| AppUse {
            key: app.key.clone(),
            name: app.name.clone(),
            kind: app.kind,
            mean: (used / measured_ms) as f32,
            cov_s: (measured_ms / 1000.).round() as u32,
        });
        uses.collect()
    }

    /// The buckets that lie in this time from their beginning to their end.
    pub fn whole_inside<P: Borrow<Self>>(parts: &[P], range: TimeRange) -> Vec<Bucket> {
        let parts = parts.iter().map(Borrow::borrow);
        parts
            .filter(|part| part.t >= range.start && part.end() <= range.end)
            .map(Self::bucket)
            .collect()
    }

    pub(super) fn time(&self) -> TimeRange {
        TimeRange {
            start: self.t,
            end: self.end(),
        }
    }
}

/// The finest parts for each moment. A coarser part is used only if no finer one lies in it, so
/// nothing counts twice and no gap is filled with a mean from beside it.
fn chosen<P: Borrow<Part>>(tiers: &[Vec<P>], has_data: impl Fn(&Part) -> bool) -> Vec<&Part> {
    let mut chosen: Vec<&Part> = Vec::new();
    for tier in tiers {
        let finer = chosen.len();
        for part in tier.iter().map(Borrow::borrow) {
            let place = chosen[..finer].partition_point(|one| one.t < part.t);
            let next = chosen[..finer].get(place);
            if has_data(part) && next.is_none_or(|one| one.t >= part.end()) {
                chosen.push(part);
            }
        }
        chosen.sort_by_key(|part| part.t);
    }
    chosen
}

/// How much of `time` lies in `range`, from 0 to 1.
fn share_inside(time: TimeRange, range: TimeRange) -> f64 {
    let start = time.start.max(range.start);
    let end = time.end.min(range.end);
    let length = time.end - time.start;
    if end <= start || length <= 0 {
        return 0.;
    }
    (end - start) as f64 / length as f64
}

fn points_on(grid: Grid, points: impl Iterator<Item = Point>, how: Join) -> Series {
    let step = i64::from(grid.step_s);
    let first = grid.range.start;
    let count = grid.range.end.saturating_sub(first) / step;
    let mut cells = vec![Cell::default(); usize::try_from(count).unwrap_or(0)];
    for point in points {
        let Some(value) = point.value else { continue };
        let from = point.time.start.max(first);
        let to = point.time.end.min(grid.range.end);
        let mut place = from.saturating_sub(first) / step;
        while first + place * step < to {
            let start = first + place * step;
            let end = start + step;
            let share = share_inside(point.time, TimeRange { start, end });
            if let Some(cell) = cells.get_mut(place as usize) {
                cell.add(how, value, point.weight, f64::from(point.cov_ms) * share);
            }
            place += 1;
        }
    }
    let times = (0..).map(|place: i64| first + place * step);
    Series {
        step_s: grid.step_s,
        points: times.zip(cells.iter().map(|cell| cell.get(how))).collect(),
    }
}

/// For the totals of whole days.
impl Part {
    /// Adds up the totals of each app. The one with the most processor time comes first.
    pub fn add_up(totals: impl IntoIterator<Item = AppTotal>) -> Vec<AppTotal> {
        let mut sums: BTreeMap<AppKey, AppTotal> = BTreeMap::new();
        for total in totals {
            match sums.get_mut(&total.key) {
                Some(sum) => {
                    add_total(sum, &total, u32::saturating_add);
                    // The newer name counts.
                    (sum.name, sum.publisher, sum.kind) = (total.name, total.publisher, total.kind);
                }
                None => {
                    sums.insert(total.key.clone(), total);
                }
            }
        }
        let mut sums: Vec<_> = sums.into_values().collect();
        sums.sort_by_key(|sum| std::cmp::Reverse((sum.cpu_ms, sum.io)));
        sums
    }

    /// Adds the totals of these apps to those of the others. All of them are of the same day.
    pub fn leave_out_of_day(day: &mut Vec<AppTotal>, hidden: impl Fn(&AppKey) -> bool) {
        let hidden: Vec<_> = day.extract_if(.., |total| hidden(&total.key)).collect();
        for total in hidden {
            let others = App::others();
            match day.iter_mut().find(|one| one.key == others.key) {
                // They ran at the same time.
                Some(sum) => add_total(sum, &total, u32::max),
                None => day.push(AppTotal {
                    key: others.key,
                    name: others.name,
                    kind: others.kind,
                    publisher: None,
                    ..total
                }),
            }
        }
    }
}

fn add_total(sum: &mut AppTotal, other: &AppTotal, time: fn(u32, u32) -> u32) {
    sum.cov_s = time(sum.cov_s, other.cov_s);
    sum.cpu_ms = sum.cpu_ms.saturating_add(other.cpu_ms);
    sum.io = sum.io.saturating_add(other.io);
    sum.net = match (sum.net, other.net) {
        (Some(one), Some(other)) => Some(NetTotal {
            cov_s: time(one.cov_s, other.cov_s),
            rx: one.rx.saturating_add(other.rx),
            tx: one.tx.saturating_add(other.tx),
            metered: one.metered.saturating_add(other.metered),
        }),
        (one, other) => one.or(other),
    };
}

#[cfg(test)]
mod tests {
    use super::super::part::AppRow;
    use super::*;

    fn part(step_s: u32, t: i64, cpu: Option<f32>) -> Part {
        let mut part = Part::new(step_s, t);
        part.cov_ms = step_s * 1000;
        part.set(Column::Cpu, cpu);
        part
    }

    fn range(start: i64, end: i64) -> TimeRange {
        TimeRange { start, end }
    }

    fn cpu(tiers: &[Vec<Part>], grid: Grid) -> Vec<(i64, Option<f32>)> {
        Part::series(tiers, Metric::Cpu, grid).points
    }

    #[test]
    fn there_are_never_too_many_points_and_they_stay_in_place() {
        let start = 1_800_000_007;
        for (length, finest, max) in [
            (3600, 1, 300),
            (86_400, 10, 500),
            (86_400, 10, 1),
            (30 * 86_400, 300, 10_000),
        ] {
            let range = range(start, start + length);
            let grid = Grid::new(range, finest, max);
            let count = points_on(grid, std::iter::empty(), Join::Mean).points.len();
            assert!(count as u32 <= max, "{count} of {max}");
            assert!(grid.range.start <= range.start && grid.range.end >= range.end);
            assert_eq!(grid.step_s % finest, 0);
            assert_eq!(grid.range.start % i64::from(grid.step_s), 0);
        }
        let full = Grid::new(range(100, 110), 1, 10);
        assert_eq!((full.step_s, full.range), (1, range(100, 110)));

        // Questions without sense get an answer too, and not an endless one.
        for (start, end) in [(0, 0), (7, 7), (9, 2), (i64::MIN, i64::MAX), (-9, -2)] {
            for max in [0, 1, 100, u32::MAX] {
                let grid = Grid::new(range(start, end), 1, max);
                let count = points_on(grid, std::iter::empty(), Join::Mean).points.len();
                assert!(count as u32 <= max.clamp(1, Grid::MOST_POINTS));
            }
        }
    }

    #[test]
    fn a_gap_stays_a_gap() {
        let fine = vec![
            part(10, 0, Some(0.2)),
            part(10, 30, None),
            part(10, 40, Some(0.6)),
        ];
        let grid = Grid::new(range(0, 50), 10, 5);
        let expected = [
            (0, Some(0.2)),
            (10, None),
            (20, None),
            (30, None),
            (40, Some(0.6)),
        ];
        assert_eq!(cpu(std::slice::from_ref(&fine), grid), expected);
        // The minute around it knows a mean, but not for the gap.
        let minute = vec![part(60, 0, Some(0.4))];
        assert_eq!(cpu(&[fine, minute], grid), expected);
    }

    #[test]
    fn a_coarser_tier_fills_the_time_before_the_finer_one() {
        let fine = vec![part(10, 120, Some(0.2)), part(10, 130, Some(0.4))];
        let coarse = vec![part(60, 60, Some(0.9)), part(60, 120, Some(0.3))];
        let grid = Grid::new(range(60, 180), 10, 6);
        assert_eq!(grid.step_s, 20);
        let expected = [
            (60, Some(0.9)),
            (80, Some(0.9)),
            (100, Some(0.9)),
            (120, Some(0.3)),
            (140, None),
            (160, None),
        ];
        let points = cpu(&[fine, coarse], grid);
        for ((t, value), (expected_t, expected)) in points.iter().zip(expected) {
            assert_eq!(*t, expected_t);
            let near = |(one, other): (f32, f32)| (one - other).abs() < 1e-6;
            assert!(value.zip(expected).is_none_or(near));
            assert_eq!(value.is_some(), expected.is_some());
        }
    }

    #[test]
    fn a_mean_of_latencies_counts_the_transfers() {
        let latency = |t, ms: f32, ops: f32| {
            let mut part = part(10, t, None);
            part.set(Column::DiskLatency, Some(ms));
            part.set(Column::DiskOps, Some(ops));
            part
        };
        let tier = vec![
            latency(0, 100., 1.),
            latency(10, 1., 99.),
            part(10, 20, None),
        ];
        let grid = Grid::new(range(0, 30), 10, 1);
        let series = Part::series(&[tier], Metric::DiskLatency, grid);
        let (_, value) = series.points[0];
        assert!((value.unwrap() - 1.99).abs() < 1e-5);
    }

    fn with_apps(step_s: u32, t: i64, apps: &[(&str, f32)]) -> Part {
        let mut part = part(step_s, t, None);
        part.apps_cov_ms = part.cov_ms;
        let row = |(name, cpu): &(&str, f32)| {
            let key = AppKey::of_program(None, name);
            let app = App {
                key,
                ..App::others()
            };
            let mut row = AppRow::new((*name != "*").then(|| Arc::new(app)));
            row.set(AppColumn::Cpu, Some(*cpu));
            row
        };
        part.apps = apps.iter().map(row).collect();
        part
    }

    #[test]
    fn the_app_that_used_the_most_in_all_comes_first() {
        let tier = vec![
            with_apps(60, 0, &[("short", 0.9), ("long", 0.3), ("*", 0.)]),
            with_apps(60, 60, &[("long", 0.4), ("*", 0.1)]),
            with_apps(60, 120, &[("long", 0.5), ("idle", 0.), ("*", 0.1)]),
            part(60, 180, None),
        ];
        let top = Part::top_apps(std::slice::from_ref(&tier), range(0, 240), Resource::Cpu, 5);
        let top: Vec<_> = top
            .iter()
            .map(|app| (app.key.as_str(), app.cov_s))
            .collect();
        assert_eq!(top, [("exe:?/long", 180), ("exe:?/short", 180)]);
        let long = AppKey::of_program(None, "long");
        let short = AppKey::of_program(None, "short");
        let grid = Grid::new(range(0, 240), 60, 4);
        let points = |app: &AppKey| {
            let series = Part::app_series(std::slice::from_ref(&tier), app, Resource::Cpu, grid);
            let values = series.points.into_iter().map(|(_, value)| value);
            values.collect::<Vec<_>>()
        };
        assert_eq!(points(&long), [Some(0.3), Some(0.4), Some(0.5), None]);
        assert_eq!(points(&short), [Some(0.9), Some(0.), Some(0.), None]);
        let others = App::others().key;
        assert_eq!(points(&others), [Some(0.), Some(0.1), Some(0.1), None]);
    }

    #[test]
    fn the_finest_tier_that_goes_back_far_enough_comes_first() {
        let now = 10_000_000;
        let first = |back: i64| Part::tiers(range(now - back, now), now)[0].step_s;
        assert_eq!([first(60), first(3600), first(3601)], [1, 1, 10]);
        assert_eq!([first(86_401), first(8 * 86_400)], [60, 300]);
        assert_eq!(first(400 * 86_400), 300);
    }
}
