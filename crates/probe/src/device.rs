//! The thread that asks drivers: disks, drives, network adapters, graphics cards and performance
//! counters. Each of them can take long, and some never answer.

use crate::{
    collect::Entry,
    crew::Crew,
    rounds,
    shared::{Role, Shared},
};
use std::{io, sync::Arc, time::Duration};

const PATIENCE: Duration = Duration::from_secs(15);

pub(crate) fn start(shared: &Arc<Shared>, entries: &'static [Entry]) -> io::Result<Crew> {
    Crew::start(Role::Device, shared, PATIENCE, move |shift| {
        rounds::serve(shift, entries, || {});
    })
}
