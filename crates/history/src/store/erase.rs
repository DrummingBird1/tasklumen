//! Deletes what the user does not want to keep, so that nothing of it is left in the file.
//!
//! That needs more than deleting rows. SQLite leaves their content in pages that it does not need
//! any more, and in its log. And another program can have the file open: then Windows does not
//! delete it, and the log has to stay until nobody reads the old state any more. So whoever asks
//! gets the answer only when it is really gone.

use super::{FileState, Gate, expiry, recovery, writer::Writer};
use crate::{
    StoreError,
    links::Links,
    names::{self, SECONDS_OF_DAY},
    platform, records,
    rows::{Part, TABLES, Tables},
    schema::{self, Sql},
    view::View,
};
use parking_lot::Mutex;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};
use tasklumen_core::{history::TimeRange, model::AppKey};

#[derive(Debug)]
pub(super) enum Erase {
    /// What the settings do not allow any more: apps that are left out, and times that are too old.
    Unwanted,
    Time(TimeRange),
    All,
    /// Everything, and the file too. There is no new one.
    Off(PathBuf),
    /// Only what another program still reads. The rows are gone already.
    OldState,
}

/// Something that is not finished yet.
pub(super) struct Waiting {
    what: Erase,
    answer: Option<Sender<()>>,
    was_tried: bool,
}

impl Waiting {
    fn give_answer(&mut self) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(());
        }
    }
}

/// What is there after an attempt to delete the file.
enum Left {
    Nothing,
    /// A file without rows.
    Empty,
    Something,
}

impl Writer {
    /// `None`: until the next order. What needs the file waits until it is open, and that takes an
    /// order too.
    pub(super) fn longest_sleep(&self) -> Option<Duration> {
        let is_possible = |one: &Waiting| match one.what {
            Erase::All => self.wanted.is_some(),
            Erase::Off(_) => one.answer.is_some(),
            _ => self.file.is_some() && one.answer.is_some(),
        };
        let is_urgent = self.waiting.iter().any(is_possible);
        is_urgent.then_some(Duration::from_secs(1))
    }

    /// Whether the file has to be deleted before it can be used again.
    pub(super) fn is_old_file_in_the_way(&self) -> bool {
        let mut waiting = self.waiting.iter();
        waiting.any(|one| matches!(one.what, Erase::All))
    }

    /// The user wants a file again, and the old one is not gone yet.
    pub(super) fn want_again(&mut self, path: &Path) {
        for one in &mut self.waiting {
            if matches!(&one.what, Erase::Off(off) if off == path) {
                one.what = Erase::All;
            }
        }
    }

    pub(super) fn erase(&mut self, what: Erase, answer: Sender<()>) {
        self.waiting.push(Waiting {
            what,
            answer: Some(answer),
            was_tried: false,
        });
        self.go_on_erasing();
    }

    /// For what nobody waits. It is done with the next tick.
    pub(super) fn erase_later(&mut self, what: Erase) {
        self.waiting.push(Waiting {
            what,
            answer: None,
            was_tried: true,
        });
    }

    pub(super) fn go_on_erasing(&mut self) {
        for mut one in std::mem::take(&mut self.waiting) {
            match self.try_to_erase(&mut one) {
                Ok(true) => one.give_answer(),
                Ok(false) => self.waiting.push(one),
                Err(error) => {
                    self.waiting.push(one);
                    self.trouble(&error);
                }
            }
        }
        let is_deleting = self.waiting.iter().any(|one| one.answer.is_some());
        self.shared.status.lock().is_deleting = is_deleting;
    }

    /// Whether nothing is left to do.
    fn try_to_erase(&mut self, one: &mut Waiting) -> Sql<bool> {
        let patience = if std::mem::replace(&mut one.was_tried, true) {
            Duration::ZERO
        } else {
            self.limits.patience
        };
        match &one.what {
            Erase::All => return Ok(self.begin_anew(patience)),
            Erase::Off(path) => {
                let left = self.end_with(path, patience);
                if !matches!(left, Left::Something) {
                    // The file itself can go later. There is nothing in it.
                    one.give_answer();
                }
                return Ok(matches!(left, Left::Nothing));
            }
            // It is done when the file is opened.
            Erase::Unwanted if self.file.is_none() => return Ok(true),
            _ if self.file.is_none() => return Ok(self.is_off),
            Erase::Unwanted => self.erase_unwanted()?,
            Erase::Time(range) => self.erase_time(*range)?,
            Erase::OldState => {}
        }
        one.what = Erase::OldState;
        match &self.file {
            Some(file) => schema::empty_log(&file.db),
            None => Ok(false),
        }
    }

    fn begin_anew(&mut self, patience: Duration) -> bool {
        let Some(path) = self.wanted.as_ref().map(|wanted| wanted.path.clone()) else {
            return self.is_off;
        };
        self.detach();
        self.shared.gate.lock().links = Links::default();
        if matches!(self.clear(&path, patience), Left::Something) {
            return false;
        }
        if !self.is_closed {
            // If this fails, the status says it.
            let _ = self.attach();
        }
        true
    }

    fn end_with(&mut self, path: &Path, patience: Duration) -> Left {
        if self
            .wanted
            .as_ref()
            .is_none_or(|wanted| wanted.path == path)
        {
            self.detach();
            self.wanted = None;
            self.is_off = true;
            self.retry_at = None;
            self.shared.gate.lock().links = Links::default();
            self.shared.status.lock().file = FileState::None;
        }
        let left = self.clear(path, patience);
        if self.wanted.is_none() {
            self.lock = None;
        }
        left
    }

    /// Deletes the files of a history. If another program has the database open, it loses all rows
    /// instead.
    fn clear(&mut self, path: &Path, patience: Duration) -> Left {
        if schema::is_foreign(path, self.limits.steps) {
            return Left::Nothing;
        }
        let delete_bad = || {
            let mut bad = recovery::bad_files(path).into_iter();
            bad.try_for_each(|(_, file)| platform::delete_database(&file))
        };
        let are_bad_gone = platform::patiently(patience, delete_bad).is_ok();
        let is_gone = platform::patiently(patience, || platform::delete_database(path)).is_ok();
        if is_gone && are_bad_gone {
            return Left::Nothing;
        }
        // If only the files beside it are left, a new database must not get them.
        if is_gone || !path.exists() {
            return Left::Something;
        }
        match self.empty(path) {
            Ok(true) if are_bad_gone => Left::Empty,
            Ok(_) => Left::Something,
            Err(error) => {
                log::warn!("the old history is still there: {error}");
                Left::Something
            }
        }
    }

    /// Deletes every row. `false`: somebody still reads them.
    fn empty(&mut self, path: &Path) -> Result<bool, StoreError> {
        self.hold(path)?;
        let db = schema::open_to_write(path, false, self.limits.steps)?;
        let tables = TABLES.iter().flat_map(|one| [one.apps, one.pc]);
        let tables = tables.chain(["app_day", "verdict", "session", "sys_1s", "meta"]);
        let tables = tables.chain(["app WHERE id <> 0"]);
        let delete: Vec<_> = tables
            .map(|table| format!("DELETE FROM {table};"))
            .collect();
        let delete = format!(
            "PRAGMA secure_delete = ON;
             PRAGMA foreign_keys = OFF;
             BEGIN IMMEDIATE; {} COMMIT;
             VACUUM;",
            delete.concat()
        );
        let done = db.execute_batch(&delete);
        let done = done.and_then(|()| schema::empty_log(&db));
        done.map_err(|error| schema::reason(&error))
    }

    fn erase_unwanted(&mut self) -> Sql<()> {
        self.leave_out_of_file()?;
        let (now, second) = (self.shared.now(), self.shared.second());
        let keep_days = self.shared.wishes.lock().keep_days;
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        file.count(now.map(|(now, _)| now));
        // The user does not wait a day until a clock that was set can be believed.
        let now = if file.guard.believes(second) {
            second
        } else {
            file.guard.time().unwrap_or(second)
        };
        let delete = |db: &Connection| {
            schema::set_note(db, "retention_days", keep_days)?;
            expiry::delete_old(db, now, keep_days)?;
            let first_day = now.div_euclid(SECONDS_OF_DAY) - i64::from(keep_days);
            delete_unused_apps(db, first_day)
        };
        thoroughly(&file.db, &self.shared.gate, delete, |_| {})?;
        file.ids.forget();
        schema::shrink(&file.db)
    }

    /// Adds what the apps used that are left out to the sum of all others, and deletes their names.
    /// Returns whether there was something to do.
    pub(super) fn leave_out_of_file(&mut self) -> Sql<bool> {
        let Some(file) = &mut self.file else {
            return Ok(false);
        };
        let apps = self.shared.wishes.lock().left_out.clone();
        let mut ids = Vec::new();
        for key in &apps {
            ids.extend(names::id_of(&file.db, key)?);
        }
        if ids.is_empty() {
            return Ok(false);
        }
        let is_hidden = |key: &AppKey| apps.contains(key);
        let leave_out = |db: &Connection| add_to_others(db, &ids);
        thoroughly(&file.db, &self.shared.gate, leave_out, |links| {
            links.change(|part| part.leave_out(is_hidden));
        })?;
        file.ids.forget();
        Ok(true)
    }

    fn erase_time(&mut self, range: TimeRange) -> Sql<()> {
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        let view = View {
            db: Some(&file.db),
            recent: None,
        };
        let verdicts = view.numbered_verdicts(range)?;
        let delete = |db: &Connection| {
            let tables = TABLES.iter();
            let tables = tables.flat_map(|one| [(one.pc, one.step_s), (one.apps, one.step_s)]);
            for (table, length) in tables.chain([("sys_1s", 60)]) {
                let delete = format!("DELETE FROM {table} WHERE t > ?1 AND t < ?2");
                let after = range.start.saturating_sub(length.into());
                db.execute(&delete, (after, range.end))?;
            }
            let days = "DELETE FROM app_day WHERE day > ?1 AND day < ?2";
            db.execute(days, records::days_around(range))?;
            for (id, _) in &verdicts {
                db.execute("DELETE FROM verdict WHERE id = ?1", [id])?;
            }
            delete_unused_apps(db, i64::MAX)
        };
        thoroughly(&file.db, &self.shared.gate, delete, |links| {
            links.forget(range);
        })?;
        file.ids.forget();
        schema::shrink(&file.db)
    }
}

/// Runs a transaction that overwrites what it deletes. `links` gets the same change.
///
/// SQLite does not look whether something still refers to a row, because for each app it would read
/// all other tables. So `work` has to know it.
pub(super) fn thoroughly<T>(
    db: &Connection,
    gate: &Mutex<Gate>,
    work: impl FnOnce(&Connection) -> Sql<T>,
    links: impl FnOnce(&mut Links),
) -> Sql<T> {
    db.execute_batch("PRAGMA secure_delete = ON; PRAGMA foreign_keys = OFF;")?;
    let change = || {
        let change = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        let result = work(&change)?;
        let mut gate = gate.lock();
        change.commit()?;
        links(&mut gate.links);
        Ok(result)
    };
    let result = change();
    db.execute_batch("PRAGMA secure_delete = FAST; PRAGMA foreign_keys = ON;")?;
    result
}

/// Deletes the names that no row needs and that were not seen since this day. Returns their number.
pub(super) fn delete_unused_apps(db: &Connection, first_day: i64) -> Sql<usize> {
    let used = TABLES.iter().map(|tables| tables.apps).chain(["app_day"]);
    let used: Vec<_> = used
        .map(|table| format!("SELECT app_id FROM {table}"))
        .collect();
    let delete = format!(
        "DELETE FROM app
         WHERE id <> 0 AND last_seen < ?1 AND id NOT IN (
           {} UNION SELECT app_id FROM verdict WHERE app_id IS NOT NULL)",
        used.join(" UNION ")
    );
    db.execute(&delete, [first_day])
}

/// The same as [`Part::leave_out`], for all rows of the file at once.
fn add_to_others(db: &Connection, ids: &[i64]) -> Sql<()> {
    let hidden: Vec<_> = ids.iter().map(i64::to_string).collect();
    let hidden = format!("app_id IN ({})", hidden.join(", "));
    let (mut sums, mut both) = (Vec::new(), Vec::new());
    for column in Part::APP_COLUMNS {
        let (name, most) = (column.name(), column.to_number(f32::INFINITY));
        if name.ends_with("_max") {
            sums.push(format!("max({name}) AS {name}"));
            both.push(format!(
                "{name} = max(coalesce(o.{name}, h.{name}), coalesce(h.{name}, o.{name}))"
            ));
        } else {
            sums.push(format!("sum({name}) AS {name}"));
            both.push(format!(
                "{name} = min(coalesce(o.{name} + h.{name}, o.{name}, h.{name}), {most})"
            ));
        }
    }
    let (sums, both) = (sums.join(", "), both.join(", "));
    for Tables { apps, .. } in TABLES {
        db.execute_batch(&format!(
            "UPDATE {apps} AS o SET {both}
             FROM (SELECT t, {sums} FROM {apps} WHERE {hidden} GROUP BY t) AS h
             WHERE o.t = h.t AND o.app_id = 0;
             DELETE FROM {apps} WHERE {hidden};"
        ))?;
    }
    // They ran at the same time.
    db.execute_batch(&format!(
        "INSERT INTO app_day
         SELECT day, 0, max(cov), sum(cpu_ms), sum(io_kib), max(net_cov),
                sum(rx_kib), sum(tx_kib), sum(metered_kib)
         FROM app_day WHERE {hidden} GROUP BY day
         ON CONFLICT (day, app_id) DO UPDATE SET
           cov = max(cov, excluded.cov),
           cpu_ms = cpu_ms + excluded.cpu_ms,
           io_kib = io_kib + excluded.io_kib,
           net_cov = max(net_cov, excluded.net_cov),
           rx_kib = coalesce(rx_kib + excluded.rx_kib, rx_kib, excluded.rx_kib),
           tx_kib = coalesce(tx_kib + excluded.tx_kib, tx_kib, excluded.tx_kib),
           metered_kib =
             coalesce(metered_kib + excluded.metered_kib, metered_kib, excluded.metered_kib);
         DELETE FROM app_day WHERE {hidden};
         DELETE FROM verdict WHERE {hidden};"
    ))?;
    for id in ids {
        db.execute("DELETE FROM app WHERE id = ?1", [id])?;
    }
    Ok(())
}
