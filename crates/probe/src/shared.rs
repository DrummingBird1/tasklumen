//! The only way from one thread of the probe to another.
//!
//! Every lock in here is held only for a moment, never during a call that can take time. So a thread
//! that hangs cannot stop the others.

mod changes;

pub(crate) use changes::{Change, Changes};

use crate::{
    jobs::{Jobs, Source},
    options::{Screen, StartInfo, Streams},
    query::startup::StartupLog,
    win::{Clock, Effort, Event, Thread},
};
use changes::Waiting;
use parking_lot::Mutex;
use smallvec::SmallVec;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io, mem,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tasklumen_core::{
    history::UserMark,
    model::{
        Answer, Collector, ColumnSet, Consumer, Demand, Identity, Mono, Page, ProcId, Query,
        Refused, RequestId, Requests, Snapshot, Speed, Statics, Subscribers, Timetable,
        raw::{RawProcs, RawTick},
    },
};
use windows::Win32::Foundation::ERROR_INTERNAL_ERROR;

/// What a thread is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Sampler,
    Device,
    Notify,
    Watch,
    Worker,
}

impl Role {
    /// The name of its thread, for debuggers and the log.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Sampler => "probe-sampler",
            Self::Device => "probe-device",
            Self::Notify => "probe-notify",
            Self::Watch => "probe-watch",
            Self::Worker => "probe-worker",
        }
    }

    /// Nobody waits for the end of this thread. It leaves by itself when [`Shared::stopping`].
    pub(crate) fn spawn(self, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
        thread::Builder::new()
            .name(self.name().into())
            .spawn(work)
            .map(drop)
    }
}

/// What the program does at the moment. It decides how much the threads may disturb others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Situation {
    /// From the start until the first frame with real numbers.
    Starting,
    /// Somebody can see the numbers.
    Visible,
    /// Nobody sees them, but a rule has to decide quickly.
    Pending,
    /// Nobody sees them, and nothing is wrong.
    Calm,
}

impl Situation {
    fn effort(self, role: Role) -> Effort {
        match (role, self) {
            // It nearly always sleeps. At the end of the session it has 3 seconds for everything.
            (Role::Notify, _) => Effort::Full,
            (Role::Worker, Self::Starting | Self::Visible) => Effort::Low,
            (Role::Worker, Self::Pending | Self::Calm) | (_, Self::Calm) => Effort::Eco,
            _ => Effort::Full,
        }
    }
}

/// What the app asked for. The sampler makes [`Orders`] of it.
#[derive(Clone, Debug)]
pub(crate) struct Wishes {
    pub(crate) demands: Vec<(Consumer, Demand)>,
    pub(crate) speed: Speed,
    /// This window opens since this moment. Until it says what it shows, it counts as visible.
    pub(crate) opening: Option<(Consumer, Mono)>,
    /// The start is over, so that the rest of the probe can begin.
    pub(crate) settled: Option<Arc<StartInfo>>,
}

/// What the sampler tells the other threads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Orders {
    pub(crate) table: Timetable,
    /// What was read before this moment says nothing any more, because the PC slept.
    pub(crate) awake_since: Mono,
    /// The pages on the screen.
    pub(crate) pages: SmallVec<[Page; 4]>,
    /// The processes on the screen, and the columns that are shown of them.
    pub(crate) rows: Vec<ProcId>,
    pub(crate) columns: ColumnSet,
    pub(crate) streams: Streams,
    pub(crate) settled: Option<Arc<StartInfo>>,
}

#[derive(Debug)]
pub(crate) struct Question {
    pub(crate) id: RequestId,
    pub(crate) consumer: Consumer,
    pub(crate) query: Query,
}

impl Source {
    /// What has to be watched all the time for [`Query::StartupItems`]. It goes on if the question
    /// itself fails.
    pub(crate) const STARTUP_LOG: Self = Self::of(Collector::Questions, 7);
}

/// Each kind of question counts alone, so that a mistake in one does not stop the others.
impl From<&Query> for Source {
    fn from(query: &Query) -> Self {
        let kind = match query {
            Query::FileLockers { .. } => 0,
            Query::PortOwners { .. } => 1,
            Query::ProcDetails(_) => 2,
            Query::ServiceConfig(_) => 3,
            Query::StartupItems => 4,
            Query::Icon { .. } => 5,
            Query::WiFi(_) => 6,
        };
        Self::of(Collector::Questions, kind)
    }
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) clock: Clock,
    /// What each call cost, and whether it worked.
    pub(crate) jobs: Jobs,
    /// What the programs used that started with the session.
    pub(crate) startup: StartupLog,

    incoming: Mutex<RawTick>,
    latest: Mutex<Option<Arc<Snapshot>>>,
    statics: Mutex<Arc<Statics>>,
    sweep: Mutex<Option<Arc<RawProcs>>>,
    identities: Mutex<HashMap<ProcId, Arc<Identity>>>,

    wishes: Mutex<Wishes>,
    marks: Mutex<Vec<(Mono, UserMark)>>,
    orders: Mutex<Arc<Orders>>,
    changes: Mutex<Waiting>,
    screen: Mutex<Screen>,

    subscribers: Mutex<Subscribers>,
    requests: Mutex<Requests>,
    questions: Mutex<VecDeque<Question>>,
    /// The question that the worker answers now.
    current: Mutex<Option<RequestId>>,
    /// The worker hangs, and no other thread can take over.
    nobody_answers: AtomicBool,

    places: [Place; 5],
    situation: Mutex<Situation>,
    stopping: AtomicBool,
}

/// Where the thread of one role is found.
#[derive(Debug)]
struct Place {
    bell: Event,
    thread: Mutex<Option<Thread>>,
}

impl Shared {
    pub(crate) fn new(clock: Clock, statics: Statics, speed: Speed) -> io::Result<Self> {
        let now = clock.now();
        let place = || -> io::Result<Place> {
            Ok(Place {
                bell: Event::new()?,
                thread: Mutex::default(),
            })
        };
        Ok(Self {
            jobs: Jobs::new(clock.clone()),
            clock,
            startup: StartupLog::default(),
            incoming: Mutex::default(),
            latest: Mutex::default(),
            statics: Mutex::new(Arc::new(statics)),
            sweep: Mutex::default(),
            identities: Mutex::default(),
            wishes: Mutex::new(Wishes {
                demands: Vec::new(),
                speed,
                opening: None,
                settled: None,
            }),
            marks: Mutex::default(),
            orders: Mutex::new(Arc::new(Orders {
                table: Timetable::at_start(now),
                awake_since: Mono(0),
                pages: SmallVec::new(),
                rows: Vec::new(),
                columns: ColumnSet::EMPTY,
                streams: Streams::default(),
                settled: None,
            })),
            changes: Mutex::default(),
            screen: Mutex::default(),
            subscribers: Mutex::default(),
            requests: Mutex::default(),
            questions: Mutex::default(),
            current: Mutex::default(),
            nobody_answers: AtomicBool::new(false),
            places: [place()?, place()?, place()?, place()?, place()?],
            situation: Mutex::new(Situation::Starting),
            stopping: AtomicBool::new(false),
        })
    }
}

/// What was read.
impl Shared {
    /// Hands something over for the next snapshot. A thread of a [`crate::crew::Crew`] uses
    /// [`crate::crew::Shift::put`] instead.
    pub(crate) fn put(&self, tick: RawTick) {
        self.incoming.lock().absorb(tick);
    }

    /// Everything since the last call. Only the sampler takes it.
    pub(crate) fn take(&self) -> RawTick {
        mem::take(&mut *self.incoming.lock())
    }

    pub(crate) fn publish(&self, snapshot: Arc<Snapshot>) {
        *self.latest.lock() = Some(snapshot);
        self.subscribers.lock().wake_all();
    }

    pub(crate) fn latest(&self) -> Option<Arc<Snapshot>> {
        self.latest.lock().clone()
    }

    pub(crate) fn statics(&self) -> Arc<Statics> {
        self.statics.lock().clone()
    }

    /// `change` runs inside of the lock, so it must have everything ready.
    pub(crate) fn change_statics(&self, change: impl FnOnce(&mut Statics)) {
        change(Arc::make_mut(&mut self.statics.lock()));
    }

    /// Who runs now. What is known about processes that ended is forgotten, and the worker hears of
    /// the new ones.
    pub(crate) fn set_sweep(&self, sweep: Arc<RawProcs>) {
        let running: HashSet<ProcId> = sweep.rows.iter().map(|row| row.id).collect();
        *self.sweep.lock() = Some(sweep);
        let mut identities = self.identities.lock();
        identities.retain(|id, _| running.contains(id));
        let all_known = identities.len() == running.len();
        drop(identities);
        if !all_known {
            self.report(Change::Processes);
        }
    }

    pub(crate) fn sweep(&self) -> Option<Arc<RawProcs>> {
        self.sweep.lock().clone()
    }

    /// Keeps what was read about a process, and puts it into the next snapshot.
    pub(crate) fn keep_identity(&self, id: ProcId, identity: Arc<Identity>) {
        self.identities.lock().insert(id, identity.clone());
        self.put(RawTick {
            identities: vec![(id, identity)],
            ..RawTick::default()
        });
    }

    pub(crate) fn identity(&self, id: ProcId) -> Option<Arc<Identity>> {
        self.identities.lock().get(&id).cloned()
    }
}

/// From the app to the sampler, and from there to the others.
impl Shared {
    /// Changes what the app wants, and tells the sampler.
    pub(crate) fn wish(&self, change: impl FnOnce(&mut Wishes)) {
        change(&mut self.wishes.lock());
        self.ring(Role::Sampler);
    }

    pub(crate) fn wishes(&self) -> Wishes {
        self.wishes.lock().clone()
    }

    pub(crate) fn mark(&self, at: Mono, what: UserMark) {
        self.marks.lock().push((at, what));
    }

    /// What the user did since the last call.
    pub(crate) fn take_marks(&self) -> Vec<(Mono, UserMark)> {
        mem::take(&mut *self.marks.lock())
    }

    /// Tells the other threads what to do, if it is something new.
    pub(crate) fn give(&self, orders: Orders) {
        let streams = orders.streams;
        let mut current = self.orders.lock();
        if **current == orders {
            return;
        }
        let before = mem::replace(&mut *current, Arc::new(orders));
        drop(current);
        for role in [Role::Device, Role::Watch, Role::Worker] {
            self.ring(role);
        }
        if before.streams != streams {
            self.subscribers.lock().wake_one(Consumer::Service);
        }
    }

    pub(crate) fn orders(&self) -> Arc<Orders> {
        self.orders.lock().clone()
    }
}

/// Reports of Windows.
impl Shared {
    /// Tells the thread that has to look at it.
    pub(crate) fn report(&self, change: Change) {
        if self.changes.lock().add(change, self.clock.now()) {
            self.ring(change.reader());
        }
    }

    /// Takes what this thread has to look at now. A thread of a [`crate::crew::Crew`] uses
    /// [`crate::crew::Shift::changes`] instead.
    pub(crate) fn changes(&self, reader: Role) -> Changes {
        self.changes.lock().take(reader, self.clock.now())
    }

    /// When [`Self::changes`] has something for this thread.
    pub(crate) fn next_change(&self, reader: Role) -> Option<Mono> {
        self.changes.lock().next(reader)
    }

    pub(crate) fn screen(&self) -> Screen {
        *self.screen.lock()
    }

    pub(crate) fn set_screen(&self, screen: Screen) {
        *self.screen.lock() = screen;
    }
}

/// Questions.
impl Shared {
    pub(crate) fn subscribe(&self, consumer: Consumer) -> async_channel::Receiver<()> {
        self.subscribers.lock().subscribe(consumer)
    }

    pub(crate) fn ask(&self, consumer: Consumer, query: Query) -> RequestId {
        let id = self.requests.lock().open(consumer);
        self.questions.lock().push_back(Question {
            id,
            consumer,
            query,
        });
        if self.nobody_answers.load(Ordering::Acquire) {
            self.refuse_questions();
        }
        self.ring(Role::Worker);
        id
    }

    /// Whether somebody waits for an answer that the worker has not even begun.
    pub(crate) fn somebody_waits(&self) -> bool {
        !self.questions.lock().is_empty()
    }

    /// The worker hangs and nobody can take over, or that is over. While it lasts, every question
    /// gets an answer at once: that it did not work.
    pub(crate) fn set_nobody_answers(&self, nobody: bool) {
        self.nobody_answers.store(nobody, Ordering::Release);
        if nobody {
            self.refuse_questions();
        }
    }

    fn refuse_questions(&self) {
        while self.next_question().is_some() {}
    }

    /// What [`crate::crew::Shift::next_question`] gives to the worker, which asks again until
    /// nothing is left. From the first question to the end it works at full speed, because somebody
    /// waits.
    ///
    /// Nobody waits for ever: if the question before has no last answer by now, the thread that had
    /// it made a mistake or hangs, and this says so.
    pub(crate) fn next_question(&self) -> Option<Question> {
        let next = self.questions.lock().pop_front();
        let id = next.as_ref().map(|question| question.id);
        let last = mem::replace(&mut *self.current.lock(), id);
        if last.is_some() != id.is_some() {
            self.apply_effort(Role::Worker);
        }
        if let Some(last) = last
            && self.requests.lock().is_unfinished(last)
        {
            let result = Err(Refused::Failed(ERROR_INTERNAL_ERROR.0));
            self.answer(last, Answer { done: true, result });
        }
        next
    }

    /// Wakes who asked. It can be called several times with more and more results.
    pub(crate) fn answer(&self, id: RequestId, answer: Answer) {
        let consumer = self.requests.lock().put(id, answer);
        if let Some(consumer) = consumer {
            self.subscribers.lock().wake_one(consumer);
        }
    }

    /// Long work asks this from time to time, and stops when nobody waits for it.
    pub(crate) fn still_wanted(&self, id: RequestId) -> bool {
        !self.stopping() && self.requests.lock().is_open(id)
    }

    pub(crate) fn take_answer(&self, id: RequestId) -> Option<Answer> {
        self.requests.lock().take(id)
    }

    pub(crate) fn cancel(&self, id: RequestId) {
        self.requests.lock().cancel(id);
        self.questions.lock().retain(|question| question.id != id);
    }
}

/// Threads.
impl Shared {
    /// It rings when the thread has something to do before its time is up.
    pub(crate) fn bell(&self, role: Role) -> &Event {
        &self.place(role).bell
    }

    pub(crate) fn ring(&self, role: Role) {
        self.bell(role).ring();
    }

    /// The calling thread works in this role from now on.
    pub(crate) fn enlist(&self, role: Role) {
        match Thread::current() {
            Ok(thread) => *self.place(role).thread.lock() = Some(thread),
            Err(error) => log::warn!("{} keeps its priority: {error}", role.name()),
        }
        self.apply_effort(role);
    }

    /// Call it before a window opens, and not after: a thread that saves power could not show that
    /// the processor is busy.
    pub(crate) fn set_situation(&self, situation: Situation) {
        let before = mem::replace(&mut *self.situation.lock(), situation);
        for role in [Role::Sampler, Role::Device, Role::Watch, Role::Worker] {
            if before.effort(role) != situation.effort(role) {
                self.apply_effort(role);
            }
        }
    }

    /// A window opens in a moment, so nobody saves power any more.
    pub(crate) fn hurry(&self) {
        let start = *self.situation.lock() == Situation::Starting;
        if !start {
            self.set_situation(Situation::Visible);
        }
    }

    pub(crate) fn effort(&self, role: Role) -> Effort {
        let somebody_waits = role == Role::Worker && self.current.lock().is_some();
        if somebody_waits {
            Effort::Full
        } else {
            self.situation.lock().effort(role)
        }
    }

    /// How late a thread may wake up. The longer, the more the processor can sleep.
    pub(crate) fn delay(&self) -> Duration {
        Duration::from_millis(match *self.situation.lock() {
            // The second reading, and with it the first load, must not come later than planned.
            Situation::Starting => 0,
            Situation::Visible => 50,
            Situation::Pending | Situation::Calm => 200,
        })
    }

    /// So much later than the others the sampler wakes up, so that it finds what they have read at
    /// the same moment.
    pub(crate) fn lag(&self) -> Duration {
        const READING: Duration = Duration::from_millis(15);
        match self.delay() {
            Duration::ZERO => Duration::ZERO,
            delay => delay.saturating_add(READING),
        }
    }

    /// Ends all threads that do not hang.
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        for place in &self.places {
            // On a busy PC it could take minutes otherwise until a thread notices.
            if let Some(thread) = &*place.thread.lock() {
                thread.set_effort(Effort::Full);
            }
            place.bell.ring();
        }
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    fn apply_effort(&self, role: Role) {
        // The lock is held to the end, so that of two changes at once the last one counts.
        if let Some(thread) = &*self.place(role).thread.lock() {
            thread.set_effort(self.effort(role));
        }
    }

    fn place(&self, role: Role) -> &Place {
        let [sampler, device, notify, watch, worker] = &self.places;
        match role {
            Role::Sampler => sampler,
            Role::Device => device,
            Role::Notify => notify,
            Role::Watch => watch,
            Role::Worker => worker,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
