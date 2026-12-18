//! The names of the rules and of everything that they can say.
//!
//! The numbers are stored in the history. A number is never used again for something else.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! rules {
    ($($id:ident $number:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum RuleId {
            $($id = $number,)*
        }

        impl RuleId {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$id => stringify!($id)),* }
            }
        }
    };
}

rules! {
    R01 1,
    R02 2,
    R03 3,
    R04 4,
    R05 5,
    R06 6,
    R07 7,
    R08 8,
    R09 9,
    R10 10,
    R11 11,
    R12 12,
}

impl RuleId {
    pub fn number(self) -> u16 {
        self as u16
    }

    /// 0 stands for a state without a rule, so it gives `None` like any unknown number.
    pub fn from_number(number: u16) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|rule| rule.number() == number)
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

macro_rules! variants {
    (@rule) => { None };
    (@rule $rule:ident) => { Some(RuleId::$rule) };
    ($($id:ident $number:literal $name:literal $($rule:ident)? [$($arg:ident)*],)*) => {
        /// One sentence, without its values.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum VariantId {
            $(#[serde(rename = $name)] $id = $number,)*
        }

        impl VariantId {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            /// The name of the message in the translations.
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),* }
            }

            /// The rule that says it; `None` for the sentences about a state.
            pub fn rule(self) -> Option<RuleId> {
                match self { $(Self::$id => variants!(@rule $($rule)?)),* }
            }

            /// The values in the sentence.
            pub fn args(self) -> &'static [ArgName] {
                match self { $(Self::$id => &[$(ArgName::$arg),*]),* }
            }
        }
    };
}

variants! {
    Checking 1 "verdict-checking" [],
    Calm 2 "verdict-calm" [],
    CalmWithNote 3 "verdict-calm-with-note" [],
    UnsureNormal 4 "verdict-unsure-normal" [],
    UnsureBusy 5 "verdict-unsure-busy" [],
    UnsureMissing 6 "verdict-unsure-missing" [Count],
    UnsureBack 7 "verdict-unsure-back" [],

    MemLowNamed 101 "mem-low-named" R01 [Free Total App Size],
    MemLowGrowing 102 "mem-low-growing" R01 [App From To],
    MemLow 103 "mem-low" R01 [Free Total],
    MemCommit 104 "mem-commit" R01 [],
    MemCommitEvent 105 "mem-commit-event" R01 [],

    CpuNamed 201 "cpu-named" R02 [Pct App Share],
    CpuForeground 202 "cpu-foreground" R02 [App Share],
    CpuMany 203 "cpu-many" R02 [Pct Count],
    CpuBusy 204 "cpu-busy" R02 [Pct],
    CpuDriver 205 "cpu-driver" R02 [],
    CpuOneCore 206 "cpu-one-core" R02 [App],

    DiskBusyNamed 301 "disk-busy-named" R03 [App Speed],
    DiskBusyLikely 302 "disk-busy-likely" R03 [App],
    DiskBusy 303 "disk-busy" R03 [],
    DiskBusyOther 304 "disk-busy-other" R03 [Drive],
    DiskSlow 305 "disk-slow" R03 [Latency],
    DiskSilent 306 "disk-silent" R03 [],

    ThrottleHeat 401 "throttle-heat" R04 [Pct],
    ThrottlePower 402 "throttle-power" R04 [Pct],
    ThrottleSaver 403 "throttle-saver" R04 [],

    UpdateInstalling 501 "update-installing" R05 [Pct],
    UpdateInstallingDisk 502 "update-installing-disk" R05 [Pct],
    UpdateMaintenance 503 "update-maintenance" R05 [Pct],
    UpdateMaintenanceDisk 504 "update-maintenance-disk" R05 [Pct],
    UpdateRunning 505 "update-running" R05 [],
    UpdateRestart 506 "update-restart" R05 [],

    AvScan 601 "av-scan" R06 [Pct],
    AvScanDisk 602 "av-scan-disk" R06 [Pct],
    AvScanPlain 603 "av-scan-plain" R06 [],
    AvBusy 604 "av-busy" R06 [Pct],

    MemGrowingMinutes 701 "mem-growing-minutes" R07 [App From To Minutes],
    MemGrowingHours 702 "mem-growing-hours" R07 [App From To Hours],

    GpuBusy 801 "gpu-busy" R08 [Pct App],
    GpuBusyGeneric 802 "gpu-busy-generic" R08 [Pct],
    GpuOwn 803 "gpu-own" R08 [App],
    GpuMemory 804 "gpu-memory" R08 [Size Total],

    StartupBusy 901 "startup-busy" R09 [Count],

    SpaceLow 1001 "space-low" R10 [Drive Free Total],
    SpaceCritical 1002 "space-critical" R10 [Drive Free],

    NetFull 1101 "net-full" R11 [],
    NetFullNamed 1102 "net-full-named" R11 [App Speed],
    NetLoss 1103 "net-loss" R11 [Pct],
    NetOffline 1104 "net-offline" R11 [],

    HungNamed 1201 "hung-named" R12 [App],
    HungMany 1202 "hung-many" R12 [Count],
}

impl VariantId {
    pub fn number(self) -> u16 {
        self as u16
    }

    pub fn from_number(number: u16) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|variant| variant.number() == number)
    }
}

impl fmt::Display for VariantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The name of a value in a sentence. The translations use the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArgName {
    App,
    Count,
    /// What a network adapter receives. `Up` is what it sends.
    Down,
    Drive,
    Free,
    From,
    Hours,
    Latency,
    /// From here on it counts, or up to here it is normal.
    Limit,
    Minutes,
    /// A part of the whole processor, disk or other thing that the sentence is about.
    Pct,
    /// The part of an app, on the same scale as `Pct`.
    Share,
    Size,
    Speed,
    To,
    Total,
    Up,
}

impl ArgName {
    pub fn name(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Count => "count",
            Self::Down => "down",
            Self::Drive => "drive",
            Self::Free => "free",
            Self::From => "from",
            Self::Hours => "hours",
            Self::Latency => "latency",
            Self::Limit => "limit",
            Self::Minutes => "minutes",
            Self::Pct => "pct",
            Self::Share => "share",
            Self::Size => "size",
            Self::Speed => "speed",
            Self::To => "to",
            Self::Total => "total",
            Self::Up => "up",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn numbers_lead_back_to_the_same_thing() {
        for rule in RuleId::ALL {
            assert_eq!(RuleId::from_number(rule.number()), Some(*rule));
        }
        assert_eq!(RuleId::from_number(0), None);
        for variant in VariantId::ALL {
            assert_eq!(VariantId::from_number(variant.number()), Some(*variant));
            let by_number = RuleId::from_number(variant.number() / 100);
            assert_eq!(variant.rule(), by_number, "{variant}");
        }
        assert_eq!(VariantId::from_number(0), None);
    }

    #[test]
    fn every_sentence_has_its_own_name_and_every_rule_has_one() {
        let names: HashSet<_> = VariantId::ALL.iter().map(|v| v.name()).collect();
        assert_eq!(names.len(), VariantId::ALL.len());
        for rule in RuleId::ALL {
            let speaks = VariantId::ALL.iter().any(|v| v.rule() == Some(*rule));
            assert!(speaks, "{rule}");
        }
    }

    #[test]
    fn json_and_the_translations_use_the_same_names() {
        for variant in VariantId::ALL {
            let json = serde_json::to_string(variant).unwrap();
            assert_eq!(json, format!("\"{variant}\""));
            for arg in variant.args() {
                let json = serde_json::to_string(arg).unwrap();
                assert_eq!(json, format!("\"{}\"", arg.name()));
            }
        }
    }
}
