//! Finds what slows the PC down, and says so in one sentence.
//!
//! - It gives exactly one state, at most one headline and at most two notes.
//! - A test whose signal is missing is not evaluated. That is not the same as "false".
//! - An app is named only with measured evidence. The text says what was measured, and never that
//!   the app is the cause.
//! - Every action is a suggestion. Nothing here starts, ends or changes anything.
//! - The same frames always give the same verdicts. There is no clock, no chance and no text in a
//!   human language in here, and only `+ - * /`, `floor` and comparisons of `f64`, so that every
//!   processor gives the same result.

mod attribution;
mod below;
mod calm;
mod candidate;
mod condition;
mod devices;
mod engine;
mod frame;
mod ids;
mod math;
mod proof;
mod rank;
mod reading;
mod standing;
mod states;
mod sweep;
mod thresholds;
mod track;
mod unsure;
mod verdict;
mod windows_parts;
mod windows_work;

mod r01_memory;
mod r02_processor;
mod r03_disk;
mod r04_throttle;
mod r05_update;
mod r06_antivirus;
mod r07_growth;
mod r08_graphics;
mod r09_startup;
mod r10_space;
mod r11_network;
mod r12_hung;

pub use attribution::{Level, Subject};
pub use condition::Hold;
pub use engine::Engine;
pub use frame::Frame;
pub use ids::{ArgName, RuleId, VariantId};
pub use proof::{Bar, BarName, Basis, HeadId, NoteId, Picture, Proof, ReasonId, ShortId};
pub use standing::{Device, Standing};
pub use thresholds::{Thresholds, UnknownThreshold};
pub use verdict::{
    ActionId, Arg, Args, Confidence, Evidence, Finding, SettingsLink, Slot, Unsure, Verdict,
    VerdictState,
};

use crate::model::SignalSet;

/// Everything that a rule looks at.
pub const fn needs(rule: RuleId) -> SignalSet {
    SignalSet::of(match rule {
        RuleId::R01 => r01_memory::NEEDS,
        RuleId::R02 => r02_processor::NEEDS,
        RuleId::R03 => r03_disk::NEEDS,
        RuleId::R04 => r04_throttle::NEEDS,
        RuleId::R05 => r05_update::NEEDS,
        RuleId::R06 => r06_antivirus::NEEDS,
        RuleId::R07 => r07_growth::NEEDS,
        RuleId::R08 => r08_graphics::NEEDS,
        RuleId::R09 => r09_startup::NEEDS,
        RuleId::R10 => r10_space::NEEDS,
        RuleId::R11 => r11_network::NEEDS,
        RuleId::R12 => r12_hung::NEEDS,
    })
}
