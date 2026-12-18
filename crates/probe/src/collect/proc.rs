//! The list of all processes.

use super::{Collect, Entry};
use crate::{
    nt::processes::{self, ProcessList},
    rounds::Turn,
    shared::Role,
    win::Clock,
};
use std::sync::Arc;
use tasklumen_core::model::{Collector, ProcId, Row, SignalId, SignalSet, Why, raw::RawTick};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Processes,
    role: Role::Sampler,
    rows: &[Row::Sweep],
    signals: SignalSet::of(&[
        SignalId::CpuIdlePrio,
        SignalId::ProcList,
        SignalId::ProcCpu,
        SignalId::ProcMaxThreadCpu,
        SignalId::ProcWsPrivate,
        SignalId::ProcCommit,
        SignalId::ProcHandles,
        SignalId::ProcThreads,
        SignalId::ProcIo,
        SignalId::ProcDisk,
        SignalId::ProcStarted,
        // Windows starts some processes anew with every start, also after a fast one.
        SignalId::SessionLastStart,
    ]),
    changes: &[],
    early: true,
    on_bell: false,
    make: &|| Box::<Processes>::default(),
};

#[derive(Default)]
struct Processes {
    list: ProcessList,
}

impl Collect for Processes {
    fn collect(&mut self, turn: &Turn<'_>) {
        let now = turn.shared().clock.now();
        turn.put(RawTick {
            procs: turn.run(Collector::Processes, || self.list.read(now).map(Arc::new)),
            ..RawTick::default()
        });
    }
}

/// Only who runs at this moment. Whoever got a bare number from Windows finds its process here, if
/// this list is read after the number.
pub(crate) fn running() -> Result<Vec<ProcId>, Why> {
    processes::running(Clock::Windows.now())
}
