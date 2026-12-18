//! The threads that can hang. Somebody has to look after them, and the sampler never hangs.

use crate::{collect::Entry, crew::Crew, shared::Shared, watch, worker};
use std::{io, sync::Arc, time::Duration};
use tasklumen_core::model::Mono;

pub(super) struct Crews {
    there: Vec<Crew>,
    /// They begin only once the start is settled.
    missing: Vec<Start>,
    /// When to try again after a failure.
    retry: Option<Mono>,
}

type Start = fn(&Arc<Shared>, &'static [Entry]) -> io::Result<Crew>;

impl Crews {
    const REST: Duration = Duration::from_secs(10);

    pub(super) fn new(there: Vec<Crew>) -> Self {
        Self {
            there,
            missing: vec![watch::start, worker::start],
            retry: None,
        }
    }

    /// The start is settled, so from now on every thread is there, and a second one is ready in case
    /// that it hangs.
    pub(super) fn complete(&mut self, shared: &Arc<Shared>, entries: &'static [Entry]) {
        let now = shared.clock.now();
        if self.missing.is_empty() || self.retry.is_some_and(|retry| now < retry) {
            return;
        }
        for crew in &mut self.there {
            crew.prepare();
        }
        // It fails only if there is no memory left, and that can end.
        self.retry = Some(now.plus(Self::REST));
        self.missing.retain(|start| match start(shared, entries) {
            Ok(mut crew) => {
                crew.prepare();
                self.there.push(crew);
                false
            }
            Err(error) => {
                log::error!("a part of the probe cannot begin: {error}");
                true
            }
        });
    }

    /// See [`Crew::supervise`].
    pub(super) fn supervise(&mut self) {
        for crew in &mut self.there {
            crew.supervise();
        }
    }
}
