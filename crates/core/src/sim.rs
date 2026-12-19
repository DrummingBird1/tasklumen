//! A PC that does not exist: for the demo in the browser, for tests of the screen and of the rules,
//! and for pictures.
//!
//! It makes raw counters and sends them through the same [`crate::derive`] and [`crate::rules`] as a
//! real PC. With the same seed, everything happens in the same way each time.

mod answers;
mod catalog;
mod collect;
mod hardware;
mod icon;
mod noise;
mod past;
mod pc;
mod play;
mod scenario;
mod scenarios;
mod stories;
mod world;

pub use pc::Pc;
pub use scenario::{
    Actor, Deed, DiskWith, Report, Scenario, Whole, app, disk, memory_runs_out, pc, scan_begins,
    scan_ends, service, update_begins, update_is_installed, windows_part,
};
pub use scenarios::scenarios;
pub use stories::Story;

use crate::{
    history::{HistorySink, MemStore, Past, UserMark},
    model::{
        Actions, Answer, Consumer, Demand, Mono, ProbeSource, ProcId, Query, Refused, RequestId,
        Requests, Snapshot, Speed, Statics, Subscribers,
    },
    rules::Frame,
};
use play::{Play, Wishes};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// It has no thread. Time goes on only in [`ProbeSource::pump`].
///
/// The story begins with the first call of it, which makes the first snapshot. After 150 ms there
/// can be a second one, with everything that needs two readings. From then on there is one each
/// second, if somebody calls that often. Between two calls that lie more than ten minutes apart
/// the PC was asleep.
#[derive(Debug)]
pub struct SimProbe {
    story: Story,
    scenario: Scenario,
    seed: u64,
    start: i64,
    statics: Arc<Statics>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    /// `None` until the first pump.
    play: Option<Play>,
    latest: Option<Arc<Snapshot>>,
    demands: Vec<(Consumer, Demand)>,
    speed: Speed,
    subscribers: Subscribers,
    requests: Requests,
    /// Questions from before the first pump.
    waiting: Vec<(RequestId, Query)>,
    history: Option<MemStore>,
}

impl SimProbe {
    /// `start` is the calendar time at which the story begins: seconds since 1970, UTC. It decides
    /// which time of the day it is there.
    pub fn new(story: Story, seed: u64, start: i64) -> Self {
        Self {
            story,
            ..Self::play(story.scenario(), seed, start)
        }
    }

    /// Plays a scenario of its own. For [`Self::story`] it counts as a calm one.
    pub fn play(scenario: Scenario, seed: u64, start: i64) -> Self {
        Self {
            story: Story::Calm,
            statics: Arc::new(hardware::statics(&scenario.pc, start)),
            scenario,
            seed,
            start,
            state: Mutex::default(),
        }
    }

    pub fn story(&self) -> Story {
        self.story
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn start(&self) -> i64 {
        self.start
    }

    /// The best time for the first pump: so long ago Windows started on this PC. With an earlier
    /// one, Windows has just started, and less has happened.
    pub fn begins(&self) -> Mono {
        Mono(self.scenario.pc.up_s * 1000)
    }

    /// What happened on this PC in the 30 days before the start, for [`MemStore::with_past`]. It is
    /// the same each time, and it has gaps, as on a real PC.
    pub fn past(&self) -> impl Iterator<Item = Past> + use<> {
        past::past(&self.scenario.pc, self.seed, self.start)
    }

    /// From now on this store gets every snapshot, with what the rules say about it.
    pub fn record(&self, store: MemStore) {
        self.lock().history = Some(store);
    }

    /// The setting "update speed".
    pub fn set_update_speed(&self, speed: Speed) {
        self.lock().speed = speed;
    }

    /// What the user said about the sentence on the screen.
    pub fn user_marked(&self, what: UserMark) {
        let state = &mut *self.lock();
        let Some(play) = &mut state.play else {
            return;
        };
        if what == UserMark::StillSlow {
            play.user_says_slow();
        }
        if let (Some(history), Some(at)) = (&mut state.history, play.at()) {
            history.user_marked(at, what);
        }
    }

    /// Ends a process, as the user can do on a real PC. Whatever it did in the story stops. The
    /// first process of an app takes the others with it.
    pub fn end_process(&self, id: ProcId) -> Result<(), Refused> {
        match &mut self.lock().play {
            Some(play) => play.world.end_process(id),
            None => Err(Refused::Ended),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn answer(&mut self, id: RequestId, query: Query) {
        let Some(play) = &self.play else {
            self.waiting.push((id, query));
            return;
        };
        let answer = answers::answer(&query, &play.world, play.now());
        if let Some(consumer) = self.requests.put(id, answer) {
            self.subscribers.wake_one(consumer);
        }
    }
}

/// The apps of the story close at once when they are asked.
impl Actions for SimProbe {
    fn ask_to_close(&self, ids: &[ProcId]) -> Result<(), Refused> {
        ids.iter().try_for_each(|id| self.end_process(*id))
    }

    fn end(&self, id: ProcId) -> Result<(), Refused> {
        self.end_process(id)
    }

    fn efficiency(&self, id: ProcId, on: bool) -> Result<(), Refused> {
        match &mut self.lock().play {
            Some(play) => play.world.efficiency(id, on),
            None => Err(Refused::Ended),
        }
    }

    /// The simulated PC has no files to show.
    fn show_file(&self, _path: &str) -> Result<(), Refused> {
        Ok(())
    }
}

impl ProbeSource for SimProbe {
    fn statics(&self) -> Arc<Statics> {
        self.statics.clone()
    }

    fn latest(&self) -> Option<Arc<Snapshot>> {
        self.lock().latest.clone()
    }

    fn subscribe(&self, consumer: Consumer) -> async_channel::Receiver<()> {
        self.lock().subscribers.subscribe(consumer)
    }

    fn set_demand(&self, consumer: Consumer, demand: Demand) {
        let state = &mut *self.lock();
        let before = state
            .demands
            .iter()
            .position(|(other, _)| *other == consumer);
        let before = before.map(|place| state.demands.swap_remove(place).1);
        let same_rows = before.is_some_and(|before| before.rows == demand.rows);
        if let Some(play) = state.play.as_mut().filter(|_| !same_rows) {
            play.rows_changed();
        }
        state.demands.push((consumer, demand));
    }

    fn request(&self, consumer: Consumer, query: Query) -> RequestId {
        let state = &mut *self.lock();
        let id = state.requests.open(consumer);
        state.answer(id, query);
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
        let play = state
            .play
            .get_or_insert_with(|| Play::new(&self.scenario, self.seed, self.start, now));
        let wishes = Wishes {
            demands: &state.demands,
            speed: state.speed,
        };
        if let Some(snapshot) = play.go_on(now, wishes) {
            if let (Some(history), Some(verdict)) = (&mut state.history, &snapshot.verdict) {
                history.push(&Frame::from(&snapshot), verdict);
            }
            state.latest = Some(Arc::new(snapshot));
            state.subscribers.wake_all();
        }
        for (id, query) in std::mem::take(&mut state.waiting) {
            state.answer(id, query);
        }
    }
}

#[cfg(test)]
mod tests;
