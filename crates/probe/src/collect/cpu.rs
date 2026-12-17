//! The time that each logical processor spent, of all processor groups.

use super::{Collect, Entry};
use crate::{nt::system, rounds::Turn, shared::Role};
use tasklumen_core::model::{
    Collector, Row, SignalId, SignalSet, Why,
    raw::{RawCpu, RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Cpu,
    role: Role::Sampler,
    rows: &[Row::Fast],
    signals: SignalSet::of(&[
        SignalId::CpuTotal,
        SignalId::CpuPerLp,
        SignalId::CpuInterrupts,
    ]),
    changes: &[],
    early: true,
    on_bell: false,
    make: &|| Box::new(Cpu),
};

struct Cpu;

impl Collect for Cpu {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            cpu: turn.run(Collector::Cpu, read),
            ..RawTick::default()
        });
    }
}

fn read() -> Result<RawCpu, Why> {
    let per_lp = system::processors()?;
    Ok(RawCpu { per_lp })
}
