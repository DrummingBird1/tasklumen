//! The thread that opens files and other processes, asks services, and answers questions.

use crate::{
    collect::Entry,
    crew::{Crew, Shift},
    query, rounds,
    shared::{Role, Shared},
    win::Apartment,
};
use std::{io, sync::Arc, time::Duration};

/// Longer than for the others, because a file can lie on a disk that has to start first.
const PATIENCE: Duration = Duration::from_secs(30);

/// Not before the start is settled.
pub(crate) fn start(shared: &Arc<Shared>, entries: &'static [Entry]) -> io::Result<Crew> {
    Crew::start(Role::Worker, shared, PATIENCE, move |shift| {
        // Without COM, what needs it fails and says so.
        let _com = Apartment::enter()
            .inspect_err(|error| log::warn!("there is no COM: {error}"))
            .ok();
        rounds::serve(shift, entries, || answer_questions(shift));
    })
}

/// Somebody waits for an answer, and for nothing else here. So the questions come first.
fn answer_questions(shift: &Shift<'_>) {
    while let Some(question) = shift.next_question() {
        shift.run(&question.query, || {
            query::answer(&question, shift.shared());
            Ok(())
        });
    }
}
