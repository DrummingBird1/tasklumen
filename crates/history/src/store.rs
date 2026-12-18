//! The store of the running app.

mod erase;
mod expiry;
mod flush;
mod guard;
mod limits;
mod recovery;
#[cfg(test)]
mod tests;
mod writer;

use crate::{
    StoreError,
    links::Links,
    schema::{self, Sql},
    view::{Gap, View, answer_with_views},
};
use erase::Erase;
use limits::Limits;
use parking_lot::Mutex;
use rusqlite::Connection;
use std::{
    collections::BTreeSet,
    fmt,
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    time::{Duration, SystemTime},
};
use tasklumen_core::{
    history::{
        AppTotal, AppUse, Bucket, HistoryRead, HistorySink, MemStore, Metric, Resource, Series,
        StoredVerdict, TimeRange, UserMark,
    },
    model::{AppKey, Mono},
    rules::{Frame, Verdict},
};
use writer::{Order, Writer};

/// On which PC the numbers were measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcFacts {
    pub os_build: u32,
    pub ram_mib: u32,
    /// Logical processors.
    pub cpus: u32,
}

/// What the settings can say about the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub file: FileState,
    /// Something that the user deleted is still in the file, because another program reads it.
    pub is_deleting: bool,
    /// When a damaged file was replaced for the last time, in seconds since 1970, UTC.
    pub replaced: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FileState {
    /// Nobody wants one. The history is only in memory.
    #[default]
    None,
    InUse,
    /// There is too little room on the drive. It goes on as soon as there is more.
    DiskFull,
    /// It was damaged twice in a day, so the drive is probably failing. The history is only in
    /// memory until the next start.
    Unreliable,
    /// After [`StoreError::Failed`] it is tried again every ten minutes.
    Failed(StoreError),
}

/// What comes in stays in memory. A thread of its own writes it from time to time, so nobody else
/// waits for the disk. A clone is another way to the same store.
#[derive(Clone)]
pub struct SqliteStore(Arc<Handle>);

struct Handle {
    shared: Arc<Shared>,
    limits: Limits,
    /// To the thread with the file. There is none before somebody needs it. When the last store is
    /// dropped, the thread writes the rest and ends.
    orders: OnceLock<Sender<Order>>,
}

/// What the thread and everybody else use.
struct Shared {
    pc: PcFacts,
    memory: MemStore,
    gate: Mutex<Gate>,
    schedule: Mutex<Schedule>,
    wishes: Mutex<Wishes>,
    status: Mutex<Status>,
    /// The thread was told about the last tick, but it did not get to it yet.
    has_tick: AtomicBool,
}

/// Whoever holds it sees the file and the memory at the same moment: nothing moves from one to the
/// other.
#[derive(Default)]
struct Gate {
    reader: Option<Connection>,
    links: Links,
}

#[derive(Default)]
struct Schedule {
    /// The clocks of the newest frame.
    now: Option<(Mono, i64)>,
    ticked: Option<Mono>,
    is_window_open: bool,
}

/// What the user has set.
struct Wishes {
    keep_days: u32,
    left_out: BTreeSet<AppKey>,
}

impl Shared {
    /// The clocks of the newest frame.
    fn now(&self) -> Option<(Mono, i64)> {
        self.schedule.lock().now
    }

    /// Seconds since 1970. Before the first frame only the clock of the PC knows them.
    fn second(&self) -> i64 {
        let since_1970 = || SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        match self.now() {
            Some((_, second)) => second,
            None => since_1970().map_or(0, |time| time.as_secs() as i64),
        }
    }
}

impl SqliteStore {
    /// So often the thread writes while a window is open. Then a chart that another program draws is
    /// never far behind.
    const WITH_WINDOW: Duration = Duration::from_secs(60);
    /// The same while there is no window. Each time costs the disk less than two longer ones.
    const WITHOUT_WINDOW: Duration = Duration::from_secs(300);

    /// Begins in memory only. This costs nothing, so it can be done before the first frame.
    pub fn in_memory(pc: PcFacts) -> Self {
        Self::with_limits(pc, Limits::default())
    }

    fn with_limits(pc: PcFacts, limits: Limits) -> Self {
        let shared = Shared {
            pc,
            memory: MemStore::default(),
            gate: Mutex::default(),
            schedule: Mutex::default(),
            wishes: Mutex::new(Wishes {
                keep_days: 30,
                left_out: BTreeSet::new(),
            }),
            status: Mutex::default(),
            has_tick: AtomicBool::new(false),
        };
        Self(Arc::new(Handle {
            shared: Arc::new(shared),
            limits,
            orders: OnceLock::new(),
        }))
    }

    /// Begins with a file. Only the one running app may call it. `may_migrate` says that this
    /// version will not be replaced by an older one any more, so the file may get a format that the
    /// older one cannot read.
    pub fn open(file: &Path, pc: PcFacts, may_migrate: bool) -> Result<Self, StoreError> {
        let store = Self::in_memory(pc);
        store.attach(file, may_migrate)?;
        Ok(store)
    }

    /// From now on there is a file too. It also gets what was recorded before.
    ///
    /// This waits until the file is open, which takes some seconds if it is damaged. After an error
    /// the history goes on in memory. It can be called again, for example when the format may change.
    pub fn attach(&self, file: &Path, may_migrate: bool) -> Result<(), StoreError> {
        let answer = self.order(|answer| Order::Attach {
            file: file.into(),
            may_migrate,
            answer,
        });
        let stopped = || Err(StoreError::Failed("its thread does not run".into()));
        answer.recv().unwrap_or_else(|_| stopped())
    }

    /// Writes everything and lets go of the file, for the end of the program and for an update. The
    /// store goes on in memory, and [`Self::attach`] can take the file again.
    ///
    /// `false`: it was not done in this time. What is missing then are some minutes, not the file.
    pub fn close(&self, at_most: Duration) -> bool {
        let is_running = self.0.orders.get().is_some();
        !is_running || self.order(Order::Close).recv_timeout(at_most).is_ok()
    }

    /// Writes everything, for example because the PC goes to sleep. `false` as for [`Self::close`].
    pub fn save(&self, at_most: Duration) -> bool {
        let is_running = self.0.orders.get().is_some();
        !is_running || self.order(Order::Save).recv_timeout(at_most).is_ok()
    }

    /// The user ends the program, so what the PC does afterwards nobody can know. Before
    /// [`Self::close`].
    pub fn quit(&self) {
        self.0.shared.memory.quit();
    }

    pub fn set_window_open(&self, is_open: bool) {
        self.0.shared.schedule.lock().is_window_open = is_open;
    }

    /// Until [`Self::resume`], nothing that comes in is recorded.
    pub fn pause(&self) {
        self.0.shared.memory.pause();
        if self.0.orders.get().is_some() {
            self.order(Order::Save);
        }
    }

    pub fn resume(&self) {
        self.0.shared.memory.resume();
    }

    /// Nothing is kept longer than this. What is older is deleted at once.
    pub fn keep_for(&self, days: u32) {
        let seconds = days.saturating_mul(24 * 60 * 60);
        self.0.shared.memory.keep_for(seconds);
        let before = std::mem::replace(&mut self.0.shared.wishes.lock().keep_days, days);
        if days < before && self.0.orders.get().is_some() {
            self.erase(Erase::Unwanted, Duration::ZERO);
        }
    }

    /// Replaces the list of the apps that are recorded only in the sum of all others, also for the
    /// time that is already over. `false`: the names are not gone from the file in this time, but
    /// the thread goes on trying.
    pub fn leave_out(&self, apps: BTreeSet<AppKey>, at_most: Duration) -> bool {
        self.0.shared.memory.leave_out(apps.clone());
        self.0.shared.wishes.lock().left_out = apps;
        self.0.orders.get().is_none() || self.erase(Erase::Unwanted, at_most)
    }

    /// Deletes everything that touches this time. What has no finer parts is deleted whole.
    /// `false` as for [`Self::leave_out`], also if the app has not opened the file yet.
    pub fn delete(&self, range: TimeRange, at_most: Duration) -> bool {
        self.0.shared.memory.forget(range);
        self.erase(Erase::Time(range), at_most)
    }

    /// Deletes everything, and begins with a new file if there was one. `false` as for
    /// [`Self::delete`].
    pub fn delete_all(&self, at_most: Duration) -> bool {
        self.0.shared.memory.forget_all();
        // From now on nobody sees the old file any more, however long it takes to delete it.
        *self.0.shared.gate.lock() = Gate::default();
        self.erase(Erase::All, at_most)
    }

    /// Deletes the file and goes on in memory. If the user does not want a file, call it at every
    /// start: the last time another program may have had the file open. `false` as for
    /// [`Self::leave_out`].
    pub fn turn_off(&self, file: &Path, at_most: Duration) -> bool {
        self.erase(Erase::Off(file.into()), at_most)
    }

    pub fn status(&self) -> Status {
        self.0.shared.status.lock().clone()
    }

    /// Runs something on the thread with the file. So the app can set its priority.
    pub fn on_its_thread(&self, what: impl FnOnce() + Send + 'static) {
        self.send(Order::Run(Box::new(what)));
    }

    fn erase(&self, what: Erase, at_most: Duration) -> bool {
        let answer = self.order(|answer| Order::Erase(what, answer));
        answer.recv_timeout(at_most).is_ok()
    }

    fn order<T>(&self, order: impl FnOnce(Sender<T>) -> Order) -> mpsc::Receiver<T> {
        let (answer, receiver) = mpsc::channel();
        self.send(order(answer));
        receiver
    }

    fn send(&self, order: Order) {
        let orders = self.0.orders.get_or_init(|| {
            let (orders, receiver) = mpsc::channel();
            let writer = Writer::new(self.0.shared.clone(), self.0.limits);
            let thread = std::thread::Builder::new().name("history".into());
            if let Err(error) = thread.spawn(move || writer.run(&receiver)) {
                log::error!("no thread for the history: {error}");
            }
            orders
        });
        // Without a thread nobody answers, and whoever waits notices that.
        let _ = orders.send(order);
    }

    fn ask<T: Default>(&self, question: impl Fn(&View<'_>) -> Sql<T>) -> T {
        let shared = &self.0.shared;
        let Gate { reader, links } = &mut *shared.gate.lock();
        let recent = Some((&shared.memory, &*links));
        let db = reader.as_ref();
        question(&View { db, recent }).unwrap_or_else(|error| {
            log::warn!("no answer from the file: {}", schema::reason(&error));
            if schema::is_damage(&error) {
                // So the next question does not meet the same damage.
                *reader = None;
                self.send(Order::Damaged);
            }
            question(&View { db: None, recent }).unwrap_or_default()
        })
    }
}

impl HistorySink for SqliteStore {
    fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict) {
        let shared = &self.0.shared;
        shared.memory.clone().push(frame, verdict);
        let is_due = {
            let mut schedule = shared.schedule.lock();
            schedule.now = Some((frame.now, frame.unix_s));
            let pause = if schedule.is_window_open {
                Self::WITH_WINDOW
            } else {
                Self::WITHOUT_WINDOW
            };
            let ticked = *schedule.ticked.get_or_insert(frame.now);
            let is_due = frame.now.since(ticked) >= pause;
            if is_due {
                schedule.ticked = Some(frame.now);
            }
            is_due
        };
        let is_running = self.0.orders.get().is_some();
        if is_due && is_running && !shared.has_tick.swap(true, Ordering::AcqRel) {
            self.send(Order::Tick);
        }
    }

    fn user_marked(&mut self, at: Mono, what: UserMark) {
        self.0.shared.memory.clone().user_marked(at, what);
    }
}

answer_with_views!(SqliteStore);

/// Without the path, because that contains the name of the user.
impl fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut store = f.debug_struct("SqliteStore");
        store.field("status", &self.status());
        store.finish_non_exhaustive()
    }
}
