//! Memory of the whole PC, and how much of it is moved to and from the disk.

use super::{Collect, Entry};
use crate::{nt::system, rounds::Turn, shared::Role, win::sampling};
use tasklumen_core::model::{
    Collector, Row, Sig, SignalId, SignalSet, Why,
    raw::{RawMem, RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Memory,
    role: Role::Sampler,
    rows: &[Row::Fast],
    signals: SignalSet::of(&[
        SignalId::MemTotal,
        SignalId::MemAvailable,
        SignalId::MemCommit,
        SignalId::MemCommitLimit,
        SignalId::MemPageReads,
        SignalId::MemPages,
    ]),
    changes: &[],
    early: true,
    on_bell: false,
    make: &|| Box::new(Memory),
};

struct Memory;

impl Collect for Memory {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            mem: turn.run(Collector::Memory, read),
            ..RawTick::default()
        });
    }
}

fn read() -> Result<RawMem, Why> {
    let (total, available) = sampling::memory()?;
    let commit = Sig::from(sampling::commit());
    Ok(RawMem {
        total,
        available,
        commit: commit.map(|commit| commit.used),
        commit_limit: commit.map(|commit| commit.limit),
        paged_pool: commit.map(|commit| commit.paged_pool),
        nonpaged_pool: commit.map(|commit| commit.nonpaged_pool),
        paging: system::paging().into(),
    })
}
