//! The list of everything that Tasklumen measures.

use super::Row;
use crate::rules::RuleId;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Who needs a signal. The history is not in the list, because it only records what runs anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsedBy {
    Rule(RuleId),
    /// The decision that the PC is fine.
    Calm,
    /// A page shows it.
    Ui,
    /// The details behind the sentence.
    Evidence,
    /// How often things are read.
    Cadence,
    /// Which processes form an app.
    Grouping,
    /// The order of the findings.
    Ranking,
    /// Nothing works without it.
    Everything,
}

/// Short names for the table below.
mod user {
    use super::{RuleId, UsedBy};

    pub(super) const R01: UsedBy = UsedBy::Rule(RuleId::R01);
    pub(super) const R02: UsedBy = UsedBy::Rule(RuleId::R02);
    pub(super) const R03: UsedBy = UsedBy::Rule(RuleId::R03);
    pub(super) const R04: UsedBy = UsedBy::Rule(RuleId::R04);
    pub(super) const R05: UsedBy = UsedBy::Rule(RuleId::R05);
    pub(super) const R06: UsedBy = UsedBy::Rule(RuleId::R06);
    pub(super) const R07: UsedBy = UsedBy::Rule(RuleId::R07);
    pub(super) const R08: UsedBy = UsedBy::Rule(RuleId::R08);
    pub(super) const R09: UsedBy = UsedBy::Rule(RuleId::R09);
    pub(super) const R10: UsedBy = UsedBy::Rule(RuleId::R10);
    pub(super) const R11: UsedBy = UsedBy::Rule(RuleId::R11);
    pub(super) const R12: UsedBy = UsedBy::Rule(RuleId::R12);
    pub(super) use super::UsedBy::{Cadence, Calm, Everything, Evidence, Grouping, Ranking, Ui};
}

macro_rules! signals {
    ($($id:ident $name:literal $row:ident [$($user:ident)+],)*) => {
        /// One measured quantity. Its name is stable: it is used in JSON, in recordings and in the
        /// list of what is missing.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum SignalId {
            $(#[serde(rename = $name)] $id,)*
        }

        impl SignalId {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),* }
            }

            /// The row of the timetable that decides how often it is read.
            pub fn row(self) -> Row {
                match self { $(Self::$id => Row::$row),* }
            }

            pub fn used_by(self) -> &'static [UsedBy] {
                match self { $(Self::$id => &[$(user::$user),+]),* }
            }
        }
    };
}

signals! {
    CpuTotal "cpu.total" Fast [R02 R04 R05 R06 R09 Calm Ui],
    CpuPerLp "cpu.per_lp" Fast [Ui],
    CpuInterrupts "cpu.interrupts" Fast [R02],
    CpuIdlePrio "cpu.idle_prio" Sweep [R02 R05 R06 R09 Calm],
    CpuLimit "cpu.limit" Limit [R04],
    CpuSpeed "cpu.speed" PagePdh [Ui],

    MemTotal "mem.total" Fast [R01 R07 Calm Ui],
    MemAvailable "mem.available" Fast [R01 Calm Ui],
    MemCommit "mem.commit" Fast [R01],
    MemCommitLimit "mem.commit_limit" Fast [R01],
    MemPageReads "mem.page_reads" Fast [R01],
    MemPages "mem.pages" Fast [R01 Calm],
    MemComposition "mem.composition" PagePdh [Ui],

    DiskActive "disk[].active" Fast [R03 R05 R06 R09 Calm],
    DiskLatency "disk[].latency" Fast [R01 R03 R09 Calm],
    DiskRead "disk[].read" Fast [R03 Ui],
    DiskWrite "disk[].write" Fast [R03 Ui],
    DiskReadOps "disk[].read_ops" Fast [R01 R03],
    DiskWriteOps "disk[].write_ops" Fast [R01 R03],
    DiskQueue "disk[].queue" Fast [Ui Evidence],
    DiskMedia "disk[].media" Once [R03 R09 Calm],
    DiskFixed "disk[].fixed" Once [R01 R03 R05 R09 Calm],
    DiskRoles "disk[].roles" Once [R01 R03 R05 R09 Calm],
    DiskTemp "disk[].temp" DiskTemp [Ui],

    VolMap "vol[].map" Once [R03 R10 Ui],
    VolFree "vol[].free" Space [R10],
    VolTotal "vol[].total" Space [R10],

    NicRx "nic[].rx" Net [R11 Ui],
    NicTx "nic[].tx" Net [R11 Ui],
    NicLink "nic[].link" Net [R11],
    NicDefault "nic.default" Push [R11],
    TcpSent "tcp.sent" Net [R11],
    TcpResent "tcp.resent" Net [R11],
    NetOnline "net.online" Push [R11],
    NetMetered "net.metered" Push [Ui],

    GpuLoad "gpu[].load" Gpu [R08],
    GpuDedicated "gpu[].dedicated" Gpu [R08],
    GpuDedicatedTotal "gpu[].dedicated_total" Gpu [R08],
    GpuTemp "gpu[].temp" GpuSensors [Ui],
    GpuFan "gpu[].fan" GpuSensors [Ui],
    GpuPower "gpu[].power" GpuSensors [Ui],

    ThermalLimit "thermal.limit" Limit [R04],
    ThermalReason "thermal.reason" Limit [R04],
    PowerMode "power.mode" Push [R04 Cadence],
    PowerSource "power.source" Minute [R04 Cadence Ui],

    SessionSignin "session.signin" Once [R09],
    SessionLastStart "session.last_start" Once [R05 R06],
    UpdateRestartPending "update.restart_pending" RestartPending [R05],

    ProcList "proc.list" Sweep [Everything],
    ProcCpu "proc.cpu" Sweep [R02 R05 R06 R09],
    ProcMaxThreadCpu "proc.max_thread_cpu" Sweep [R02],
    ProcWsPrivate "proc.ws_private" Sweep [R01 Ui],
    ProcCommit "proc.commit" Sweep [R07 Ui],
    ProcHandles "proc.handles" Sweep [Ui Evidence],
    ProcThreads "proc.threads" Sweep [Ui Evidence],
    ProcIo "proc.io" Sweep [R03 R05 R06 R09],
    ProcDisk "proc.disk" Sweep [R03 Ui],
    ProcNet "proc.net" Service [R11 Ui],
    ProcGpu "proc.gpu" GpuProcess [R08 Ui],
    ProcStarted "proc.started" Sweep [R09],

    WinHung "win.hung" Windows [R12],
    WinFocus "win.focus" Windows [Ranking R02 R03 R08 R12],
    SvcPids "svc.pids" Minute [R05 R06 Grouping],

    EvUpdate "ev.update" Push [R05],
    EvDefender "ev.defender" Push [R06],
    EvLowCommit "ev.low_commit" Push [R01],
    EvFwLimit "ev.fw_limit" Push [R04],
    EvThermal "ev.thermal" Push [R04],
}

impl SignalId {
    /// The signals that come from the event log of Windows.
    pub const EVENTS: &[Self] = &[
        Self::EvUpdate,
        Self::EvDefender,
        Self::EvLowCommit,
        Self::EvFwLimit,
        Self::EvThermal,
    ];
}

impl fmt::Display for SignalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A set of signals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SignalSet(u128);

impl SignalSet {
    pub const EMPTY: Self = Self(0);

    /// For lists that are known when the program is built.
    pub const fn of(ids: &[SignalId]) -> Self {
        let mut set = Self::EMPTY;
        let mut place = 0;
        while place < ids.len() {
            set = set.with(ids[place]);
            place += 1;
        }
        set
    }

    pub const fn with(self, id: SignalId) -> Self {
        Self(self.0 | 1 << id as u32)
    }

    pub const fn without(self, id: SignalId) -> Self {
        Self(self.0 & !(1 << id as u32))
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, id: SignalId) -> bool {
        self.0 & (1 << id as u32) != 0
    }

    pub const fn overlaps(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = SignalId> {
        SignalId::ALL
            .iter()
            .copied()
            .filter(move |id| self.contains(*id))
    }
}

impl FromIterator<SignalId> for SignalSet {
    fn from_iter<I: IntoIterator<Item = SignalId>>(ids: I) -> Self {
        ids.into_iter().fold(Self::EMPTY, Self::with)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;
    use std::collections::HashSet;

    #[test]
    fn every_signal_has_its_own_name_and_fits_into_a_set() {
        let names: HashSet<_> = SignalId::ALL.iter().map(|id| id.name()).collect();
        assert_eq!(names.len(), SignalId::ALL.len());
        assert!(SignalId::ALL.len() <= u128::BITS as usize);
        let all: SignalSet = SignalId::ALL.iter().copied().collect();
        assert!(all.iter().eq(SignalId::ALL.iter().copied()));
        assert_eq!(all, SignalSet::of(SignalId::ALL));
    }

    #[test]
    fn a_set_forgets_only_what_it_is_told_to() {
        let set = SignalSet::of(&[SignalId::CpuTotal, SignalId::EvThermal]);
        let rest = set.without(SignalId::CpuTotal);
        assert!(!rest.contains(SignalId::CpuTotal));
        assert!(rest.contains(SignalId::EvThermal));
        assert!(set.overlaps(rest));
        assert!(!rest.overlaps(SignalSet::of(&[SignalId::CpuTotal])));
    }

    #[test]
    fn the_json_name_is_the_stable_name() {
        for id in SignalId::ALL {
            let json = serde_json::to_string(id).unwrap();
            assert_eq!(json, format!("\"{id}\""));
            assert_eq!(serde_json::from_str::<SignalId>(&json).unwrap(), *id);
        }
    }

    /// A rule whose signal nobody reads never fires, and nobody would notice.
    #[test]
    fn each_rule_needs_exactly_the_signals_that_name_it() {
        for rule in RuleId::ALL {
            let named: SignalSet = SignalId::ALL
                .iter()
                .copied()
                .filter(|id| id.used_by().contains(&UsedBy::Rule(*rule)))
                .collect();
            let needed = rules::needs(*rule);
            let difference: Vec<_> = SignalId::ALL
                .iter()
                .filter(|id| named.contains(**id) != needed.contains(**id))
                .collect();
            assert!(difference.is_empty(), "{rule}: {difference:?}");
        }
    }
}
