//! What limits the speed of the processor: the power management.
//!
//! Heat is the other reason, but there is no harmless way to ask for it. Windows counts it in
//! `Thermal Zone Information`, and after a program had read that, a laptop stayed at 1.4 GHz until it
//! was restarted. So nothing here may ever read it, not even a test.

use super::{Collect, Entry, power};
use crate::{rounds::Turn, shared::Role};
use tasklumen_core::model::{
    Collector, Row, SignalId, SignalSet, Why,
    raw::{RawTick, Reading},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Limits,
    role: Role::Device,
    rows: &[Row::Limit],
    signals: SignalSet::of(&[
        SignalId::CpuLimit,
        SignalId::ThermalLimit,
        SignalId::ThermalReason,
    ]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::new(Limits),
};

struct Limits;

impl Collect for Limits {
    fn collect(&mut self, turn: &Turn<'_>) {
        let processor_power = turn.run(Collector::Limits, power::processors);
        let thermal_zones = processor_power.as_ref().map(|reading| Reading {
            at: reading.at,
            data: Err(Why::NotSupported),
        });
        turn.put(RawTick {
            processor_power,
            thermal_zones,
            ..RawTick::default()
        });
    }
}
