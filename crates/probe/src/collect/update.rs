//! Whether Windows waits for a restart to finish an update.

use super::{Collect, Entry};
use crate::{
    rounds::Turn,
    shared::{Change, Role},
    win::objects::restart_pending,
};
use tasklumen_core::model::{Collector, Row, SignalId, SignalSet, raw::RawTick};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::UpdateState,
    role: Role::Worker,
    rows: &[Row::RestartPending],
    signals: SignalSet::of(&[SignalId::UpdateRestartPending]),
    changes: &[Change::Updates],
    early: false,
    on_bell: false,
    make: &|| Box::new(UpdateState),
};

struct UpdateState;

impl Collect for UpdateState {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            restart_pending: turn.run(Collector::UpdateState, restart_pending),
            ..RawTick::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::Apartment;

    #[test]
    fn this_windows_says_whether_it_waits() {
        let _com = Apartment::enter().unwrap();
        restart_pending().unwrap();
    }
}
