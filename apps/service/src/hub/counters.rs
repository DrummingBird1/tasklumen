//! Who gets counters, and what has to be counted for that.

use super::{Answer, ConnId, Hub, State};
use crate::os::{Os, later};
use crate::probe::Reading;
use crate::samples::Subscription;
use std::time::Duration;
use tasklumen_ipc::ids::Mono;
use tasklumen_ipc::msg::{Error, Event, Reply, Request, Streams};

/// To begin with the network counters is expensive. So they go on for a while when nobody reads
/// them, in case that somebody comes back.
const NET_REST: Duration = Duration::from_secs(60);

/// What the sampler has to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) streams: Streams,
    /// Somebody wants a sample now.
    pub(crate) is_due: bool,
    /// When to ask again, if nobody wakes it before. `None`: not at all.
    pub(crate) wait: Option<Duration>,
}

impl<O: Os> State<O> {
    /// Somebody does not read the network counters any more.
    pub(super) fn rest_net(&mut self, now: Mono, streams: Streams) {
        if streams.contains(Streams::NET) {
            self.net_until = Some(later(now, NET_REST));
        }
    }
}

impl<O: Os> Hub<O> {
    pub(super) fn subscribe(
        &self,
        state: &mut State<O>,
        now: Mono,
        id: ConnId,
        request: &Request,
    ) -> Result<Answer<O>, Error> {
        let new = match *request {
            Request::Subscribe {
                streams,
                interval_ms,
            } => {
                if streams.is_empty() || !self.available.contains(streams) {
                    return Err(Error::Unsupported);
                }
                Some(Subscription::new(streams, interval_ms, now))
            }
            _ => None,
        };
        let (member, _) = state.member(id).ok_or(Error::Unsupported)?;
        let old = std::mem::replace(&mut member.subscription, new);
        if let Some(old) = old {
            state.rest_net(now, old.streams);
        }
        self.os.wake_sampler();
        Ok(Answer::Reply(Reply::Ok))
    }

    pub(crate) fn wanted(&self) -> Wanted {
        let now = self.os.now();
        let state = self.lock();
        let mut streams = Streams::empty();
        let mut next = state.net_until.filter(|until| *until > now);
        if next.is_some() {
            streams |= Streams::NET;
        }
        for connection in state.connections.values() {
            let member = connection.member.as_ref();
            let Some(subscription) = member.and_then(|member| member.subscription.as_ref()) else {
                continue;
            };
            streams |= subscription.streams;
            // One that is closing gets nothing more, so nobody waits for it.
            if !connection.is_closing {
                next = Some(next.map_or(subscription.due, |next| next.min(subscription.due)));
            }
        }
        Wanted {
            streams,
            is_due: next.is_some_and(|next| next <= now),
            wait: next.map(|next| next.since(now)),
        }
    }

    pub(crate) fn publish(&self, reading: &Reading) {
        let now = self.os.now();
        for connection in self.lock().connections.values_mut() {
            let member = connection.member.as_mut();
            let subscription = member.and_then(|member| member.subscription.as_mut());
            let sample = subscription.and_then(|new| new.sample(now, reading));
            if let Some(sample) = sample {
                let event = Event::Sample(Box::new(sample));
                connection.mailbox.event(now, &event);
            }
        }
    }
}
