//! The thread that looks at the windows of other programs and reads the event log.

use crate::{
    collect::Entry,
    crew::Crew,
    rounds,
    shared::{Role, Shared},
};
use std::{io, sync::Arc, time::Duration};

const PATIENCE: Duration = Duration::from_secs(15);

/// Not before the start is settled.
pub(crate) fn start(shared: &Arc<Shared>, entries: &'static [Entry]) -> io::Result<Crew> {
    Crew::start(Role::Watch, shared, PATIENCE, move |shift| {
        rounds::serve(shift, entries, || {});
    })
}
