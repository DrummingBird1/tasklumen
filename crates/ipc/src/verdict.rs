//! The sentence about the PC and what it is based on, on its way from the app to `tl why`.
//!
//! These types mirror those of the rule engine, with a limit for everything that can be long.
//! Rules, sentences and signals travel by their stable names, so a reader of another version can
//! at least show a name that it does not know.

use crate::bounded::{BStr, BVec, Text, Word};
use crate::ids::{Mono, ProcId};
use crate::page::PageRef;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerdictWire {
    pub state: VerdictState,
    /// The headline has not held for its full time yet.
    pub early: bool,
    /// The cause of the headline has just gone.
    pub ended: bool,
    /// Only with [`VerdictState::Finding`].
    pub headline: Option<Finding>,
    pub also: BVec<Finding, 2>,
    /// The signals that a rule wanted and that could not be read.
    pub missing: BVec<Word<32>, 128>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerdictState {
    Checking,
    Calm,
    Finding,
    NotSure(Unsure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unsure {
    /// Too much could not be read.
    Blind,
    /// The PC is busy, but no single reason stands out.
    Busy,
    /// Everything that can be measured is normal, and the user says that the PC is slow.
    Normal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Such as `R01`.
    pub rule: Word<8>,
    /// The name of the sentence, such as `cpu-one-core`.
    pub variant: Word<48>,
    /// One for each value in the sentence.
    pub args: BVec<Arg, 8>,
    pub subject: Option<Subject>,
    pub evidence: BVec<Evidence, 32>,
    pub score: f32,
    pub confidence: Confidence,
    /// The best place that it may take.
    pub slot: Slot,
    pub action: ActionId,
    pub since: Mono,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Arg {
    App {
        /// The number of the app group in the running app.
        group: u32,
        /// The same for this app after a restart.
        key: BStr<1024>,
        title: Title,
    },
    Drive(char),
    Bytes(u64),
    /// Bytes per second.
    Speed(f32),
    /// From 0 to 1.
    Share(f32),
    /// Milliseconds.
    Latency(f32),
    Count(u32),
    Minutes(u32),
    Hours(u32),
}

/// What an app is called. The reader translates the last three.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Title {
    Name(Text<256>),
    /// A service host with this one service.
    ServiceHost(Text<256>),
    /// A service host with this many services.
    SharedHost(u32),
    VirtualMachines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub group: u32,
    pub level: Level,
}

/// How sure it is that this app is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Named,
    Likely,
}

/// One row of the table behind the sentence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Evidence {
    Limit {
        /// Such as `disk[].active`.
        signal: Word<32>,
        value: Arg,
        limit: Arg,
        held_s: u16,
    },
    App {
        group: u32,
        title: Title,
        value: Arg,
    },
    Process {
        id: ProcId,
        name: Text<768>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence {
    High,
    Medium,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Slot {
    Headline,
    Also,
}

/// What the app offers beside the sentence. A reader can name it but not trigger it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionId {
    AskToClose,
    AskToReopen,
    OpenPage(PageRef),
    OpenSettings(SettingsLink),
    CoolingHelp,
    RecordMinute,
    StillSlow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingsLink {
    WindowsUpdate,
    WindowsSecurity,
    BatterySaver,
    PowerSleep,
    StorageSense,
    NetworkStatus,
}
