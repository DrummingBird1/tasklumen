//! The collectors. Each of them copies what one part of Windows says into a type of
//! `tasklumen_core::model::raw`, or says why it cannot.
//!
//! A collector does not decide when it runs, and it calculates nothing. Every file has an [`Entry`]
//! that says what the rest of the probe has to know about it, and [`ALL`] is the list of them.

// On the thread that makes the snapshots. They must never wait for anything.
pub(crate) mod cpu;
pub(crate) mod mem;
pub(crate) mod proc;

// On the thread that asks drivers.
pub(crate) mod disk;
pub(crate) mod gpu;
pub(crate) mod gpu_proc;
pub(crate) mod net;
pub(crate) mod pdh;
pub(crate) mod power;
pub(crate) mod thermal;
pub(crate) mod volume;

// On the thread that looks at the windows of other programs.
pub(crate) mod events;
pub(crate) mod windows;

// On the thread that opens files and other processes.
pub(crate) mod hardware;
pub(crate) mod identity;
pub(crate) mod security;
pub(crate) mod self_test;
pub(crate) mod services;
pub(crate) mod sessions;
pub(crate) mod update;

use crate::{
    query::{columns, ports},
    rounds::Turn,
    shared::{Change, Role},
};
use tasklumen_core::model::{Collector, Row, SignalSet};

/// Reads one part of Windows again and again.
///
/// What it needs from one time to the next is in the value, which stays on one thread. If that
/// thread hangs, another one goes on with a new value.
pub(crate) trait Collect {
    /// Reads what [`Turn::due`] says and hands it over with [`Turn::put`]. Every call into Windows
    /// that can fail or take long goes through [`Turn::run`]. Different calls need different sources.
    ///
    /// After a mistake in one of the calls this value is dropped, and a new one makes the others.
    fn collect(&mut self, turn: &Turn<'_>);

    /// Nobody has needed it for half a minute. Whatever costs something while it is not used can be
    /// closed now.
    fn rest(&mut self) {}
}

/// What the rest of the probe has to know about a collector.
pub(crate) struct Entry {
    pub(crate) collector: Collector,
    /// The thread on which it runs.
    pub(crate) role: Role,
    /// They say how often it reads. The first one is the most expensive: if the probe takes too much
    /// of the processor, that one becomes slower.
    pub(crate) rows: &'static [Row],
    /// What can be known only because of it. A test makes sure that every signal is somewhere.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) signals: SignalSet,
    /// After one of these, everything that somebody needs is read again.
    pub(crate) changes: &'static [Change],
    /// It reads from the first moment on, and not only once the start is settled. So it must not
    /// use anything that loads slowly.
    pub(crate) early: bool,
    /// It also gets a turn when the bell of its thread rings: a part of Windows rings it, or the
    /// orders are new. But not while nobody needs it.
    pub(crate) on_bell: bool,
    pub(crate) make: &'static (dyn Fn() -> Box<dyn Collect> + Sync),
}

/// Every collector. Those of one thread read in this order.
pub(crate) const ALL: &[Entry] = &[
    cpu::ENTRY,
    mem::ENTRY,
    proc::ENTRY,
    // The load of the disks comes first, so that a slow question to a driver cannot hide that a disk
    // hangs.
    disk::ENTRY,
    net::ENTRY,
    thermal::ENTRY,
    gpu::ENTRY,
    power::ENTRY,
    volume::ENTRY,
    pdh::ENTRY,
    gpu_proc::ENTRY,
    gpu::SENSORS,
    disk::SENSORS,
    events::ENTRY,
    windows::ENTRY,
    // What the screen waits for comes first.
    columns::ENTRY,
    ports::ENTRY,
    identity::ENTRY,
    self_test::ENTRY,
    sessions::ENTRY,
    services::ENTRY,
    hardware::ENTRY,
    net::INTERNET,
    security::ENTRY,
    update::ENTRY,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use tasklumen_core::model::SignalId;

    /// What nobody reads, because somebody else sends it: Windows the power mode, and the optional
    /// service the traffic of each process.
    const PUSHED: &[SignalId] = &[SignalId::PowerMode, SignalId::ProcNet];

    /// A rule whose signal nobody reads never fires, and nobody would notice.
    #[test]
    fn every_signal_has_a_producer() {
        for signal in SignalId::ALL {
            let read = ALL.iter().filter(|entry| entry.signals.contains(*signal));
            let pushed = PUSHED.contains(signal);
            assert_eq!(read.clone().count() + usize::from(pushed), 1, "{signal}");
            for entry in read {
                // The last start of Windows is found in the first list of processes.
                let row = match signal {
                    SignalId::SessionLastStart => Row::Sweep,
                    _ => signal.row(),
                };
                assert!(entry.rows.contains(&row), "{signal} is never due");
            }
            assert!(!signal.used_by().is_empty(), "nobody uses {signal}");
        }
    }

    #[test]
    fn every_collector_is_there_once_and_on_a_thread_that_gives_it_turns() {
        let names: HashSet<_> = ALL.iter().map(|entry| entry.collector).collect();
        assert_eq!(names.len(), ALL.len());
        for entry in ALL {
            assert!(!entry.rows.is_empty(), "{:?}", entry.collector);
            assert_ne!(entry.role, Role::Notify, "{:?}", entry.collector);
            for change in entry.changes {
                assert_eq!(change.reader(), entry.role, "{:?}", entry.collector);
            }
        }
        // Nothing of the first snapshot may wait for the end of the start.
        let mut sampler = ALL.iter().filter(|entry| entry.role == Role::Sampler);
        assert!(sampler.all(|entry| entry.early));
    }
}
