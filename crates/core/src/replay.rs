//! Makes recordings, and plays them.

mod names;
mod recorder;

pub use recorder::Recorder;

use crate::model::{
    Answer, Consumer, Demand, Mono, ProbeSource, Query, Recording, Refused, RequestId, Requests,
    Snapshot, Statics, Subscribers,
};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Plays a recording at the speed at which it was made. The first snapshot comes with the first
/// call of [`ProbeSource::pump`], and after the last one it stands still.
///
/// The snapshots are exactly those of the recording, with the times and the sentences in it. Who
/// wants to know what the rules say today gives them to an [`crate::rules::Engine`].
#[derive(Debug)]
pub struct ReplayProbe {
    recording: Recording,
    statics: Arc<Statics>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    /// The time of the first pump.
    begins: Option<Mono>,
    /// How many snapshots had their turn.
    played: usize,
    latest: Option<Arc<Snapshot>>,
    subscribers: Subscribers,
    requests: Requests,
}

impl ReplayProbe {
    pub fn new(recording: Recording) -> Self {
        let header = &recording.header;
        let statics = Statics::at_start(header.os_build, 0, header.arch, header.logical);
        Self {
            statics: Arc::new(statics),
            recording,
            state: Mutex::default(),
        }
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ProbeSource for ReplayProbe {
    fn statics(&self) -> Arc<Statics> {
        self.statics.clone()
    }

    fn latest(&self) -> Option<Arc<Snapshot>> {
        self.lock().latest.clone()
    }

    fn subscribe(&self, consumer: Consumer) -> async_channel::Receiver<()> {
        self.lock().subscribers.subscribe(consumer)
    }

    /// A recording holds what it holds.
    fn set_demand(&self, _consumer: Consumer, _demand: Demand) {}

    /// The answer comes at once, and it is always that nothing was found: the PC is not there.
    fn request(&self, consumer: Consumer, _query: Query) -> RequestId {
        let state = &mut *self.lock();
        let id = state.requests.open(consumer);
        let answer = Answer {
            done: true,
            result: Err(Refused::NotFound),
        };
        if let Some(consumer) = state.requests.put(id, answer) {
            state.subscribers.wake_one(consumer);
        }
        id
    }

    fn take(&self, id: RequestId) -> Option<Answer> {
        self.lock().requests.take(id)
    }

    fn cancel(&self, id: RequestId) {
        self.lock().requests.cancel(id);
    }

    fn pump(&self, now: Mono) {
        let state = &mut *self.lock();
        let begins = *state.begins.get_or_insert(now);
        let snapshots = &self.recording.snapshots;
        let Some(first) = snapshots.first() else {
            return;
        };
        let at = first.at.plus(now.since(begins));
        let rest = snapshots[state.played..].iter();
        let due = rest.take_while(|snapshot| snapshot.at <= at).count();
        if due > 0 {
            state.played += due;
            state.latest = Some(Arc::new(snapshots[state.played - 1].clone()));
            state.subscribers.wake_all();
        }
    }
}

#[cfg(test)]
mod tests;
