//! Which programs and services protect this PC.

use super::{Collect, Entry};
use crate::{
    rounds::Turn,
    security_list::read,
    shared::{Change, Role},
    win::SecurityReports,
};
use tasklumen_core::model::{Collector, Row, SignalSet, raw::RawTick};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Security,
    role: Role::Worker,
    rows: &[Row::Once],
    signals: SignalSet::EMPTY,
    changes: &[Change::SecurityPrograms],
    early: false,
    on_bell: false,
    make: &|| Box::<Security>::default(),
};

#[derive(Default)]
struct Security {
    reports: Option<SecurityReports>,
}

impl Collect for Security {
    fn collect(&mut self, turn: &Turn<'_>) {
        if self.reports.is_none() {
            // Before the first look, so that no change gets lost.
            self.reports = SecurityReports::of(turn.reporter(Change::SecurityPrograms)).ok();
        }
        turn.put(RawTick {
            security: turn.run(Collector::Security, read),
            ..RawTick::default()
        });
    }
}
