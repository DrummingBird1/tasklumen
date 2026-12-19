//! What is kept of the past, and how to ask for it.
//!
//! The traits are here, with a store that lives only in memory. The store with a file is in a crate
//! of its own.

mod control;
mod downsample;
mod mem_store;

pub use control::{
    AppHistory, Deletion, Erasing, HistoryControl, HistoryState, KEEP_DAYS, LookBack, NoFile,
    NotRecorded, not_recorded,
};
pub use downsample::{Downsampler, Gap, GapKind};
pub use mem_store::MemStore;

use crate::{
    model::{AppKey, AppKind, Mono},
    rules::{Args, Frame, RuleId, VariantId, Verdict},
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};

/// How finely a part of the past is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier {
    /// The length of one [`Bucket`].
    pub step_s: u32,
    /// How far back it goes.
    pub kept_s: u32,
    /// So many apps have values of their own in a bucket. The others are added up.
    pub apps: usize,
}

const HOUR: u32 = 60 * 60;
const DAY: u32 = 24 * HOUR;

/// The finest first. All of them are filled at the same time.
pub const TIERS: [Tier; 4] = [
    Tier {
        step_s: 1,
        kept_s: HOUR,
        apps: 8,
    },
    Tier {
        step_s: 10,
        kept_s: DAY,
        apps: 8,
    },
    Tier {
        step_s: 60,
        kept_s: 7 * DAY,
        apps: 12,
    },
    Tier {
        step_s: 5 * 60,
        kept_s: 30 * DAY,
        apps: 15,
    },
];

/// The way into a store. It is called on the thread that measures, so it must never wait for a disk.
pub trait HistorySink {
    /// Takes every frame, with what the rules said about it.
    fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict);

    /// The user did something with the sentence on the screen.
    fn user_marked(&mut self, at: Mono, what: UserMark);
}

/// The way out of a store. The answers can take a moment, so do not ask on the thread of the window.
pub trait HistoryRead {
    /// One value of the whole PC over time, with at most `max_points` points.
    fn series(&self, metric: Metric, range: TimeRange, max_points: u32) -> Series;

    /// The same for one app.
    fn app_series(&self, app: &AppKey, by: Resource, range: TimeRange, max_points: u32) -> Series;

    /// The `n` apps that used the most, the largest first.
    fn top_apps(&self, range: TimeRange, by: Resource, n: u8) -> Vec<AppUse>;

    /// What every app used in all, in whole days.
    fn app_totals(&self, range: TimeRange) -> Vec<AppTotal>;

    /// The headlines of this time, the oldest first.
    fn verdicts(&self, range: TimeRange) -> Vec<StoredVerdict>;

    /// The whole minutes of this time, the oldest first. A minute in which nothing was measured is
    /// not in the list.
    fn minutes(&self, range: TimeRange) -> Vec<Bucket> {
        self.buckets(60, range)
    }

    /// The same with the buckets of the tier of this length, one of [`TIERS`]. Another length has
    /// none.
    fn buckets(&self, step_s: u32, range: TimeRange) -> Vec<Bucket>;

    /// The times in which the program ran, the oldest first. So a chart can say why there is a gap:
    /// inside of a run the PC slept or the history was paused, outside nobody measured.
    fn runs(&self, range: TimeRange) -> Vec<TimeRange>;

    /// Up to when there is data, in seconds since 1970, UTC.
    fn recorded_until(&self) -> Option<i64>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UserMark {
    /// The user followed the suggestion.
    ActionUsed = 1,
    /// "It still feels slow."
    StillSlow = 2,
}

impl UserMark {
    pub fn number(self) -> u8 {
        self as u8
    }

    /// 0 means that the user did nothing.
    pub fn from_number(number: u8) -> Option<Self> {
        [Self::ActionUsed, Self::StillSlow]
            .into_iter()
            .find(|mark| mark.number() == number)
    }
}

/// From `start` up to, but not including, `end`: seconds since 1970, UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeRange {
    pub start: i64,
    pub end: i64,
}

impl TimeRange {
    /// The time before `now`.
    pub fn last(span: Duration, now: i64) -> Self {
        Self {
            start: now.saturating_sub_unsigned(span.as_secs()),
            end: now,
        }
    }

    pub fn contains(self, time: i64) -> bool {
        (self.start..self.end).contains(&time)
    }
}

macro_rules! named {
    ($(#[$outer:meta])* $kind:ident { $($(#[$doc:meta])* $id:ident $name:literal,)* }) => {
        $(#[$outer])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $kind {
            $($(#[$doc])* #[serde(rename = $name)] $id,)*
        }

        impl $kind {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            /// Its name on the command line and in JSON.
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),* }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|one| one.name() == name)
            }
        }
    };
}

named! {
    /// Shares are from 0 to 1, sizes in bytes, rates in bytes per second.
    Metric {
        Cpu "cpu",
        /// The part of it that went to work below normal priority. Such work gives way to
        /// everything else, so it does not slow the PC down.
        CpuLow "cpu-low",
        /// The speed that the processor is allowed, as a share of its normal maximum. It is a mean
        /// like all the others.
        CpuLimit "cpu-limit",
        MemAvailable "mem-available",
        Commit "commit",
        /// The share of the time in which a disk moved memory.
        Paging "paging",
        /// Of the busiest disk.
        DiskBusy "disk-busy",
        /// Of the same disk, in milliseconds.
        DiskLatency "disk-latency",
        /// How close a disk came to what a rule would report, at most 1.25. 1 is the limit. It is
        /// computed for every sample, because later nobody knows which disk it was. See
        /// [`Thresholds::disk_strain`](crate::rules::Thresholds::disk_strain).
        DiskStrain "disk-strain",
        /// Of all disks.
        DiskRead "disk-read",
        DiskWrite "disk-write",
        /// Of the busiest graphics card.
        Gpu "gpu",
        GpuMemory "gpu-memory",
        NetReceive "net-receive",
        NetSend "net-send",
        /// The share of TCP data that had to be sent again.
        Resent "resent",
    }
}

named! {
    /// What an app can use. The units are those of [`Metric`].
    Resource {
        Cpu "cpu",
        Memory "memory",
        /// Everything it reads and writes: files, pipes, network and devices.
        Io "io",
        Gpu "gpu",
        /// Only for the time in which the optional service measured it.
        Net "net",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Series {
    /// The seconds from one point to the next.
    pub step_s: u32,
    /// The time of each point in seconds since 1970, UTC. `None` is a gap: nothing was measured.
    pub points: Vec<(i64, Option<f32>)>,
}

/// What was measured in one step of time. The values are means.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Bucket {
    /// When it begins, in seconds since 1970, UTC.
    pub t: i64,
    /// For how many of its seconds something was measured.
    pub cov_s: u32,
    /// What is not in here could not be measured.
    pub values: Vec<(Metric, f32)>,
}

impl Bucket {
    pub fn get(&self, metric: Metric) -> Option<f32> {
        let mut values = self.values.iter();
        values
            .find(|(other, _)| *other == metric)
            .map(|(_, value)| *value)
    }
}

/// What one app used on average, over the time in which it was measured.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppUse {
    pub key: AppKey,
    pub name: Arc<str>,
    pub kind: AppKind,
    pub mean: f32,
    /// For how many seconds it was measured.
    pub cov_s: u32,
}

/// What one app used in all. Processes that lived only between two readings are not in it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppTotal {
    pub key: AppKey,
    pub name: Arc<str>,
    pub kind: AppKind,
    pub publisher: Option<Arc<str>>,
    pub cov_s: u32,
    pub cpu_ms: u64,
    /// Bytes.
    pub io: u64,
    /// `None`: the optional service never measured it.
    pub net: Option<NetTotal>,
}

/// Bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct NetTotal {
    /// For how many seconds it was measured.
    pub cov_s: u32,
    pub rx: u64,
    pub tx: u64,
    /// The part of both that went over a connection that costs money.
    pub metered: u64,
}

/// A headline of the past. The sentence is made again when somebody reads it, so that an old one
/// appears in the language of today.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StoredVerdict {
    /// Seconds since 1970, UTC.
    pub t_start: i64,
    /// `None`: it is still true, or the program stopped before it ended.
    pub t_end: Option<i64>,
    /// `None`: no rule found anything, but the user said that the PC felt slow.
    pub rule: Option<RuleId>,
    pub variant: VariantId,
    /// The app in the sentence, by the name that it had then. It is not in `args`.
    pub app: Option<(AppKey, Arc<str>)>,
    pub args: Args,
    pub score: f32,
    pub user: Option<UserMark>,
}

/// A piece of a past that nobody measured: the simulated PC makes one up.
#[derive(Clone, Debug, PartialEq)]
pub enum Past {
    Bucket {
        /// Which of the [`TIERS`] it belongs to.
        step_s: u32,
        bucket: Bucket,
        /// The apps with values of their own, and one entry of the kind [`AppKind::Others`] for the
        /// rest. Together they are the whole.
        apps: Vec<AppMeans>,
    },
    /// What an app used on the day that begins at this time.
    Day {
        start: i64,
        total: AppTotal,
    },
    Verdict(StoredVerdict),
    /// The program ran in this time.
    Run(TimeRange),
}

/// What one app used in one [`Bucket`].
#[derive(Clone, Debug, PartialEq)]
pub struct AppMeans {
    pub key: AppKey,
    pub name: Arc<str>,
    pub kind: AppKind,
    /// What is not in here could not be measured.
    pub values: Vec<(Resource, f32)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lead_back_to_the_same_thing() {
        for metric in Metric::ALL {
            assert_eq!(Metric::from_name(metric.name()), Some(*metric));
        }
        for resource in Resource::ALL {
            assert_eq!(Resource::from_name(resource.name()), Some(*resource));
        }
        assert_eq!(Metric::from_name("CPU"), None);
        for mark in [UserMark::ActionUsed, UserMark::StillSlow] {
            assert_eq!(UserMark::from_number(mark.number()), Some(mark));
        }
        assert_eq!(UserMark::from_number(0), None);
    }

    #[test]
    fn every_bucket_fits_into_one_of_the_next_tier() {
        for pair in TIERS.windows(2) {
            let [fine, coarse] = pair else { unreachable!() };
            assert_eq!(coarse.step_s % fine.step_s, 0);
            assert!(coarse.kept_s > fine.kept_s && coarse.apps >= fine.apps);
        }
        for tier in TIERS {
            assert_eq!(tier.kept_s % tier.step_s, 0);
        }
    }

    #[test]
    fn a_value_that_was_not_measured_is_not_zero() {
        let bucket = Bucket {
            t: 60,
            cov_s: 60,
            values: vec![(Metric::Cpu, 0.), (Metric::DiskBusy, 0.5)],
        };
        assert_eq!(bucket.get(Metric::Cpu), Some(0.));
        assert_eq!(bucket.get(Metric::DiskBusy), Some(0.5));
        assert_eq!(bucket.get(Metric::CpuLow), None);
    }

    #[test]
    fn a_range_ends_before_its_last_second() {
        let hour = TimeRange::last(Duration::from_secs(3600), 10_000);
        assert!(hour.contains(6400) && hour.contains(9999));
        assert!(!hour.contains(6399) && !hour.contains(10_000));
        assert!(TimeRange::last(Duration::MAX, 0).contains(i64::MIN));
    }
}
