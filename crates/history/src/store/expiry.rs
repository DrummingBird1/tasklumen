//! Deletes what is too old, and keeps the file from growing without an end.

use super::{
    erase::{self, Erase},
    recovery,
    writer::Writer,
};
use crate::{
    block::MINUTE,
    platform,
    rows::TABLES,
    schema::{self, Sql},
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::time::Duration;
use tasklumen_core::{history::TIERS, model::Mono};

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

impl Writer {
    pub(super) fn expire_if_due(&mut self, now: Mono) {
        // Not at once, because the time after a start is busy enough.
        const FIRST: Duration = Duration::from_secs(60);
        const PAUSE: Duration = Duration::from_secs(60 * 60);
        let Some(file) = &mut self.file else {
            return;
        };
        if now < *file.expire_at.get_or_insert(now.plus(FIRST)) {
            return;
        }
        file.expire_at = Some(now.plus(PAUSE));
        match self.expire(now) {
            Ok(()) => {}
            Err(error) => self.trouble(&error),
        }
        self.check_once_a_week();
    }

    fn expire(&mut self, now: Mono) -> Sql<()> {
        let second = self.shared.second();
        let keep_days = self.shared.wishes.lock().keep_days;
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        file.count(Some(now));
        let is_right = second >= self.limits.earliest && file.guard.believes(second);

        let change = Transaction::new_unchecked(&file.db, TransactionBehavior::Immediate)?;
        if is_right {
            delete_old(&change, second, keep_days)?;
            delete_after(&change, second + HOUR)?;
        }
        file.guard.write(&change)?;
        let gate = self.shared.gate.lock();
        change.commit()?;
        drop(gate);
        limit_size(&file.db, self.limits.most_bytes)?;
        schema::shorten_log(&file.db)?;
        if !is_right {
            return Ok(());
        }

        // With the last row of an app its name goes too. Most times no app was away for so long, and
        // then SQLite does not look into the large tables.
        let before = second.div_euclid(DAY) - i64::from(keep_days);
        let delete = |db: &Connection| erase::delete_unused_apps(db, before);
        if erase::thoroughly(&file.db, &self.shared.gate, delete, |_| {})? > 0 {
            file.ids.forget();
            self.erase_later(Erase::OldState);
        }
        if let Some(wanted) = &self.wanted {
            for (time, bad) in recovery::bad_files(&wanted.path) {
                if time < second - 7 * DAY {
                    // It is tried again in an hour.
                    let _ = platform::delete_database(&bad);
                }
            }
        }
        Ok(())
    }

    fn check_once_a_week(&mut self) {
        let second = self.shared.second();
        if let Some(file) = &self.file
            && schema::check_if_due(&file.db, false, second).is_err()
        {
            self.repair();
        }
    }
}

/// Deletes what is older than the user wants, or than its tier goes back.
pub(super) fn delete_old(db: &Connection, now: i64, keep_days: u32) -> Sql<()> {
    let keep_s = i64::from(keep_days) * DAY;
    for tier in &TIERS {
        // A bucket stays as long as a part of it is needed.
        let before = now - keep_s.min(tier.kept_s.into()) - i64::from(tier.step_s);
        let tables = TABLES.iter().find(|tables| tables.step_s == tier.step_s);
        let (tables, before) = match tables {
            Some(tables) => ([Some(tables.pc), Some(tables.apps)], before),
            None => ([Some("sys_1s"), None], before - MINUTE),
        };
        for table in tables.into_iter().flatten() {
            let delete = format!("DELETE FROM {table} WHERE t <= ?1");
            db.execute(&delete, [before])?;
        }
    }
    let before = now - keep_s;
    let first_day = before.div_euclid(DAY);
    db.execute("DELETE FROM app_day WHERE day < ?1", [first_day])?;
    // One without an end is from the end of an earlier run, or it is still there. Some stay for
    // weeks, such as a drive that is nearly full.
    db.execute(
        "DELETE FROM verdict
         WHERE coalesce(t_end, t_start) < ?1
           AND (t_end IS NOT NULL
                OR t_start < (SELECT t_start FROM session ORDER BY id DESC LIMIT 1))",
        [before],
    )?;
    let sessions = "DELETE FROM session WHERE coalesce(t_end, t_start) < ?1";
    db.execute(sessions, [before])?;
    Ok(())
}

/// Deletes what was recorded while the clock was ahead.
fn delete_after(db: &Connection, limit: i64) -> Sql<()> {
    for table in TABLES.iter().flat_map(|tables| [tables.pc, tables.apps]) {
        let delete = format!("DELETE FROM {table} WHERE t > ?1");
        db.execute(&delete, [limit])?;
    }
    db.execute("DELETE FROM sys_1s WHERE t > ?1", [limit])?;
    let day = limit.div_euclid(DAY);
    db.execute("DELETE FROM app_day WHERE day > ?1", [day])?;
    db.execute("DELETE FROM verdict WHERE t_start > ?1", [limit])?;
    db.execute("DELETE FROM session WHERE t_start > ?1", [limit])?;
    Ok(())
}

/// The last way out, for example if a wrong clock kept everything from being deleted. The oldest
/// days go first, beginning with the tier that goes back the furthest.
fn limit_size(db: &Connection, most_bytes: i64) -> Sql<()> {
    let number = |name| db.pragma_query_one::<i64>(None, name);
    let page = number("page_size")?;
    while (number("page_count")? - number("freelist_count")?) * page > most_bytes {
        let mut tiers = TABLES.iter().rev();
        let oldest = tiers.find_map(|tables| {
            let first = format!("SELECT min(t) FROM {}", tables.pc);
            let first = db.query_row(&first, (), |row| row.get::<_, Option<i64>>(0));
            first.transpose().map(|first| (tables, first))
        });
        let Some((tables, first)) = oldest else {
            break;
        };
        let end = first?.saturating_add(DAY);
        for table in [tables.pc, tables.apps] {
            let delete = format!("DELETE FROM {table} WHERE t < ?1");
            db.execute(&delete, [end])?;
        }
    }
    if number("page_count")? * page > most_bytes {
        schema::shrink(db)?;
    }
    Ok(())
}
