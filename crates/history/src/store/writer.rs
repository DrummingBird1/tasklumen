//! The thread that has the file.

use super::{
    FileState, Shared,
    erase::{Erase, Waiting},
    guard::Guard,
    limits::Limits,
};
use crate::{
    StoreError,
    links::Links,
    names::AppIds,
    platform::{self, Lock},
    schema::{self, Sql, note, set_note},
};
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};
use std::{
    fs,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    time::Duration,
};
use tasklumen_core::model::Mono;

pub(super) enum Order {
    Attach {
        file: PathBuf,
        may_migrate: bool,
        answer: Sender<Result<(), StoreError>>,
    },
    /// Some time has passed on the clock of the frames. All work that has to be done from time to
    /// time hangs on it.
    Tick,
    Save(Sender<()>),
    Close(Sender<()>),
    /// The answer comes when nothing of it is left.
    Erase(Erase, Sender<()>),
    /// Somebody could not read the file, and gave up its connection.
    Damaged,
    Run(Box<dyn FnOnce() + Send>),
}

pub(super) struct Writer {
    pub(super) shared: Arc<Shared>,
    pub(super) limits: Limits,
    /// `None`: the app has not said yet which file there is, or there is none.
    pub(super) wanted: Option<Wanted>,
    /// The app said that there is none.
    pub(super) is_off: bool,
    /// The app has let go of the file for now.
    pub(super) is_closed: bool,
    /// Says to other processes that this one writes.
    pub(super) lock: Option<Lock>,
    pub(super) file: Option<OpenFile>,
    /// When a file that did not work is tried again.
    pub(super) retry_at: Option<Mono>,
    /// What is still to be deleted, in the order in which it was asked for.
    pub(super) waiting: Vec<Waiting>,
}

/// The file that the app wants.
#[derive(Clone, Debug)]
pub(super) struct Wanted {
    pub(super) path: PathBuf,
    may_migrate: bool,
}

pub(super) struct OpenFile {
    pub(super) db: Connection,
    pub(super) ids: AppIds,
    pub(super) guard: Guard,
    /// Up to when the guard knows how long the PC ran.
    guarded: Option<Mono>,
    pub(super) expire_at: Option<Mono>,
}

impl Writer {
    /// After so long a file that did not work is tried again.
    const RETRY: Duration = Duration::from_secs(600);

    pub(super) fn new(shared: Arc<Shared>, limits: Limits) -> Self {
        Self {
            shared,
            limits,
            wanted: None,
            is_off: false,
            is_closed: false,
            lock: None,
            file: None,
            retry_at: None,
            waiting: Vec::new(),
        }
    }

    pub(super) fn run(mut self, orders: &Receiver<Order>) {
        loop {
            let order = match self.longest_sleep() {
                Some(time) => orders.recv_timeout(time),
                None => orders.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match order {
                Ok(order) => self.contain(|writer| writer.obey(order)),
                Err(RecvTimeoutError::Timeout) => self.contain(Self::go_on_erasing),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.contain(|writer| {
            writer.flush();
            writer.close();
        });
    }

    /// A mistake in here must not end the program. Then the history goes on in memory.
    fn contain(&mut self, work: impl FnOnce(&mut Self)) {
        if panic::catch_unwind(AssertUnwindSafe(|| work(self))).is_err() {
            log::error!("the history is not written any more");
            self.detach();
            self.lock = None;
            self.retry_at = None;
            self.is_closed = true;
            let error = StoreError::Failed("an error in this program".into());
            self.shared.status.lock().file = FileState::Failed(error);
        }
    }

    pub(super) fn obey(&mut self, order: Order) {
        // Whoever asked may have stopped waiting, so nobody has to take the answer.
        match order {
            Order::Attach {
                file,
                may_migrate,
                answer,
            } => {
                let result = self.attach_to(Wanted {
                    path: file,
                    may_migrate,
                });
                let _ = answer.send(result);
            }
            Order::Tick => {
                self.shared.has_tick.store(false, Ordering::Release);
                self.tick();
            }
            Order::Save(answer) => {
                self.flush();
                let _ = answer.send(());
            }
            Order::Close(answer) => {
                self.flush();
                self.close();
                let _ = answer.send(());
            }
            Order::Erase(what, answer) => self.erase(what, answer),
            // The file can have been replaced since then.
            Order::Damaged => {
                if self.file.is_some() && self.shared.gate.lock().reader.is_none() {
                    self.repair();
                }
            }
            Order::Run(what) => what(),
        }
    }

    pub(super) fn tick(&mut self) {
        let Some((now, _)) = self.shared.now() else {
            return;
        };
        let is_time = self.retry_at.is_none_or(|at| now >= at);
        if self.file.is_none() && self.retry_at.is_some() && is_time {
            let _ = self.attach();
        }
        if self.file.is_some() && is_time {
            self.flush();
            self.expire_if_due(now);
        }
        self.go_on_erasing();
    }

    fn attach_to(&mut self, wanted: Wanted) -> Result<(), StoreError> {
        let before = self.wanted.as_ref();
        if before.is_some_and(|before| before.path != wanted.path) {
            self.close();
            self.shared.gate.lock().links = Links::default();
        }
        self.want_again(&wanted.path);
        self.wanted = Some(wanted);
        self.is_off = false;
        self.is_closed = false;
        self.attach()
    }

    /// Opens the file that the app wants, if it is not open yet.
    pub(super) fn attach(&mut self) -> Result<(), StoreError> {
        if self.is_old_file_in_the_way() {
            // If this works, the new file is open afterwards.
            self.go_on_erasing();
        }
        let result = if self.file.is_some() {
            Ok(())
        } else if self.is_old_file_in_the_way() {
            Err(StoreError::Failed(
                "the old one is still being deleted".into(),
            ))
        } else {
            self.open()
        };
        self.settle(&result);
        if result.is_ok() {
            self.go_on_erasing();
        }
        result
    }

    fn open(&mut self) -> Result<(), StoreError> {
        let Some(Wanted { path, may_migrate }) = self.wanted.clone() else {
            return Err(StoreError::NoFile);
        };
        if platform::is_on_network(&path) {
            return Err(StoreError::OnNetwork);
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| StoreError::Failed(error.to_string()))?;
        }
        self.hold(&path)?;
        let opened = schema::open_to_write(&path, may_migrate, self.limits.steps);
        let opened = opened.and_then(|db| {
            let ended: Option<i64> =
                note(&db, "clean_exit").map_err(|error| schema::reason(&error))?;
            schema::check_if_due(&db, ended == Some(0), self.shared.second())?;
            self.begin(&path, db)
        });
        match opened {
            Err(StoreError::Damaged) => {
                self.detach();
                self.replace(&path)
            }
            result => result,
        }
    }

    /// Makes sure that no other process writes the file.
    pub(super) fn hold(&mut self, path: &Path) -> Result<(), StoreError> {
        if self.lock.is_none() {
            let lock = Lock::take(path);
            self.lock = Some(lock.map_err(|error| StoreError::Failed(error.to_string()))?);
        }
        Ok(())
    }

    /// From now on the file is in use.
    pub(super) fn begin(&mut self, path: &Path, db: Connection) -> Result<(), StoreError> {
        let begin = || -> Sql<Guard> {
            let change = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)?;
            if note::<i64>(&change, "created")?.is_none() {
                set_note(&change, "created", self.shared.second())?;
            }
            set_note(&change, "app_version", env!("CARGO_PKG_VERSION"))?;
            set_note(&change, "clean_exit", 0)?;
            let keep_days = self.shared.wishes.lock().keep_days;
            set_note(&change, "retention_days", keep_days)?;
            let highest = |table| {
                let highest = format!("SELECT coalesce(max(id), 0) FROM {table}");
                change.query_row(&highest, (), |row| row.get(0))
            };
            let (verdict, session) = (highest("verdict")?, highest("session")?);
            let links = &mut self.shared.gate.lock().links;
            links.verdicts.begin_after(verdict);
            links.sessions.begin_after(session);
            let guard = Guard::read(&change)?;
            change.commit()?;
            Ok(guard)
        };
        let guard = begin().map_err(|error| schema::reason(&error))?;
        self.file = Some(OpenFile {
            db,
            ids: AppIds::default(),
            guard,
            guarded: self.shared.now().map(|(now, _)| now),
            expire_at: None,
        });
        // The user can have changed the list while the file was closed.
        self.leave_out_of_file()
            .map_err(|error| schema::reason(&error))?;
        // At the end of the last run somebody can have read an older state.
        self.erase_later(Erase::OldState);
        let reader = schema::open_to_read(path, self.limits.steps)?;
        self.shared.gate.lock().reader = Some(reader);
        Ok(())
    }

    /// Says what became of the file, and when to try again.
    pub(super) fn settle(&mut self, result: &Result<(), StoreError>) {
        if result.is_err() {
            self.detach();
        }
        let can_change = matches!(result, Err(StoreError::Failed(_)));
        if result.is_err() && !can_change {
            self.lock = None;
        }
        self.retry_at = can_change.then(|| self.later());
        self.shared.status.lock().file = match result {
            Ok(()) => FileState::InUse,
            // One damaged file was replaced. This is the second one.
            Err(StoreError::Damaged) => FileState::Unreliable,
            Err(error) => FileState::Failed(error.clone()),
        };
    }

    fn later(&self) -> Mono {
        let now = self.shared.now().map_or(Mono(0), |(now, _)| now);
        now.plus(Self::RETRY)
    }

    /// After a transaction failed. Nothing of it is in the file.
    pub(super) fn trouble(&mut self, error: &rusqlite::Error) {
        let reason = schema::reason(error);
        log::warn!("not written: {reason}");
        match error.sqlite_error_code() {
            _ if reason == StoreError::Damaged => self.repair(),
            Some(ErrorCode::DiskFull) => self.wait_for_room(),
            // The next time is soon enough.
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {}
            _ => self.settle(&Err(reason)),
        }
    }

    /// The file stays open for reading.
    pub(super) fn wait_for_room(&mut self) {
        self.retry_at = Some(self.later());
        self.shared.status.lock().file = FileState::DiskFull;
    }

    /// Everything that was in memory is in the file.
    pub(super) fn all_is_well(&mut self) {
        self.retry_at = None;
        self.shared.status.lock().file = FileState::InUse;
    }

    pub(super) fn repair(&mut self) {
        self.detach();
        if let Some(wanted) = self.wanted.clone() {
            let result = self.replace(&wanted.path);
            self.settle(&result);
        }
    }

    /// Lets go of the file without another word. Only then it can be renamed or deleted.
    pub(super) fn detach(&mut self) -> Option<OpenFile> {
        self.shared.gate.lock().reader = None;
        self.file.take()
    }

    fn close(&mut self) {
        self.go_on_erasing();
        if let Some(mut file) = self.detach() {
            file.count(self.shared.now().map(|(now, _)| now));
            let last = file.guard.write(&file.db);
            let last = last.and_then(|()| set_note(&file.db, "clean_exit", 1));
            // SQLite also copies the rest of the log into the file, and deletes the log.
            let closed = last.and_then(|()| file.db.close().map_err(|(_, error)| error));
            if let Err(error) = closed {
                log::warn!("not closed cleanly: {}", schema::reason(&error));
            }
        }
        self.is_closed = true;
        self.retry_at = None;
        self.lock = None;
        self.shared.status.lock().file = FileState::None;
    }
}

impl OpenFile {
    /// Tells the guard how long the PC ran.
    pub(super) fn count(&mut self, now: Option<Mono>) {
        if let Some(now) = now {
            let before = self.guarded.replace(now).unwrap_or(now);
            self.guard.pass(now.since(before).as_secs() as i64);
        }
    }
}
