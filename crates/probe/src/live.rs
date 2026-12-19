//! The source of data for this PC.

use crate::{
    collect::{self, Entry, windows},
    device,
    facts::facts,
    notify,
    options::{ProbeOptions, Screen, StartInfo, Streams},
    sampler::{self, Judge},
    shared::Shared,
    win::{Clock, architecture, logical_processors, os_build, os_revision},
};
use std::{io, sync::Arc};
use tasklumen_core::{
    history::UserMark,
    model::{
        Answer, Consumer, Demand, ProbeSource, Query, RequestId, ServiceLink, Snapshot, Speed,
        Statics, Surface,
        raw::{RawExtra, RawTick, Reading},
    },
};

/// Reads this PC until it is dropped.
#[derive(Debug)]
pub struct LiveProbe {
    shared: Arc<Shared>,
}

impl LiveProbe {
    /// Returns at once. The first snapshot is there a moment later, and the first one with a load
    /// follows after [`tasklumen_core::model::Timetable::SECOND_READING`].
    pub fn start(options: ProbeOptions) -> io::Result<Self> {
        Self::with(options, collect::ALL)
    }

    fn with(options: ProbeOptions, entries: &'static [Entry]) -> io::Result<Self> {
        let ProbeOptions {
            thresholds,
            history,
            speed,
            on_session_end,
            on_sleep,
        } = options;
        let judge = Judge::new(facts()?, thresholds, history);
        let statics = Statics::at_start(
            os_build(),
            os_revision(),
            architecture(),
            logical_processors(),
        );
        let shared = Arc::new(Shared::new(Clock::default(), statics, speed)?);
        // If one of the threads cannot begin, the end of this value ends the others.
        let probe = Self {
            shared: shared.clone(),
        };
        // It comes first, because the session can end at any moment.
        notify::start(&shared, on_session_end, on_sleep)?;
        let device = device::start(&shared, entries)?;
        sampler::start(shared, entries, device, judge)?;
        Ok(probe)
    }

    /// The first frame with real numbers is on the screen, or nobody waits for one. Everything that
    /// would have made the start slower begins now.
    pub fn settled(&self, info: StartInfo) {
        self.shared
            .wish(|wishes| wishes.settled = Some(Arc::new(info)));
    }

    /// Ends the saving of power before a window opens, so that its first numbers are right. It also
    /// remembers which app the user came from, because after this our own window is in front.
    /// `opens` is the one that opens it.
    pub fn before_window_opens(&self, opens: Consumer) {
        let front = self.shared.jobs.run(windows::FRONT, windows::front);
        self.shared.put(RawTick {
            front: Some(front),
            ..RawTick::default()
        });
        let now = self.shared.clock.now();
        self.shared
            .wish(|wishes| wishes.opening = Some((opens, now)));
        // It comes after the wish. Otherwise the sampler could take it back at once.
        self.shared.hurry();
    }

    pub fn set_update_speed(&self, speed: Speed) {
        self.shared.wish(|wishes| wishes.speed = speed);
    }

    /// The user did something with the sentence on the screen.
    pub fn user_marked(&self, what: UserMark) {
        self.shared.mark(self.shared.clock.now(), what);
    }

    /// What the optional service has to measure now. Ask again after each wake-up of
    /// [`Consumer::Service`].
    pub fn wanted_streams(&self) -> Streams {
        self.shared.orders().streams
    }

    /// How the connection to the optional service is.
    pub fn service_link(&self, link: ServiceLink) {
        self.shared.put(RawTick {
            service: Some(link),
            ..RawTick::default()
        });
    }

    /// What the optional service measured.
    pub fn push_extra(&self, extra: Reading<RawExtra>) {
        self.shared.put(RawTick {
            extra: Some(extra),
            ..RawTick::default()
        });
    }

    /// Whether the user can see a window at all.
    pub fn screen(&self) -> Screen {
        self.shared.screen()
    }
}

impl Drop for LiveProbe {
    /// It does not wait for the threads, because one of them can hang.
    fn drop(&mut self) {
        self.shared.stop();
    }
}

impl ProbeSource for LiveProbe {
    fn statics(&self) -> Arc<Statics> {
        self.shared.statics()
    }

    fn latest(&self) -> Option<Arc<Snapshot>> {
        self.shared.latest()
    }

    fn subscribe(&self, consumer: Consumer) -> async_channel::Receiver<()> {
        self.shared.subscribe(consumer)
    }

    fn set_demand(&self, consumer: Consumer, demand: Demand) {
        self.shared.wish(|wishes| {
            if demand.surface == Surface::Visible {
                wishes.opening.take_if(|(opens, _)| *opens == consumer);
            }
            wishes.demands.retain(|(other, _)| *other != consumer);
            wishes.demands.push((consumer, demand));
        });
    }

    fn request(&self, consumer: Consumer, query: Query) -> RequestId {
        self.shared.ask(consumer, query)
    }

    fn take(&self, id: RequestId) -> Option<Answer> {
        self.shared.take_answer(id)
    }

    fn cancel(&self, id: RequestId) {
        self.shared.cancel(id);
    }
}

#[cfg(test)]
mod tests;
