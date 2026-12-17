//! Replaces a damaged file, and saves what can still be read.

use super::writer::Writer;
use crate::{
    StoreError, platform,
    schema::{self, Sql, note, set_note},
};
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// With the column by which each is read, and what a row must be like. Names come first, because the
/// others refer to them, and then those that go back the furthest.
const TABLES: [(&str, &str, &str); 11] = [
    ("app", "id", "kind BETWEEN 0 AND 3"),
    ("session", "id", "t_end >= t_start"),
    ("verdict", "id", "t_start > 0"),
    (
        "app_day",
        "day",
        "cov <= 86400 AND cpu_ms >= 0 AND io_kib >= 0",
    ),
    ("sys_5m", "t", "t % 300 = 0 AND cov <= 300"),
    ("app_5m", "t", "t % 300 = 0 AND cov <= 300"),
    ("sys_1m", "t", "t % 60 = 0 AND cov <= 60"),
    ("app_1m", "t", "t % 60 = 0 AND cov <= 60"),
    ("sys_10s", "t", "t % 10 = 0 AND cov <= 10"),
    ("app_10s", "t", "t % 10 = 0 AND cov <= 10"),
    ("sys_1s", "slot", "t % 60 = 0 AND slot = t / 60 % 60"),
];

impl Writer {
    /// Sets the file aside and begins with a new one. The second time within a day it gives up,
    /// because then the drive is probably failing.
    pub(super) fn replace(&mut self, path: &Path) -> Result<(), StoreError> {
        const DAY: u64 = 24 * 60 * 60;
        let now = self.shared.second();
        let earlier = bad_files(path);
        if earlier.iter().any(|(time, _)| time.abs_diff(now) < DAY) {
            return Err(StoreError::Damaged);
        }
        let bad = path.with_extension(format!("bad-{now}.db"));
        let rename = || platform::rename_database(path, &bad);
        platform::patiently(self.limits.patience, rename)
            .map_err(|error| StoreError::Failed(error.to_string()))?;
        for (_, file) in earlier {
            // If this fails, the hourly job deletes it.
            let _ = platform::delete_database(&file);
        }
        log::warn!("a damaged history was replaced");
        let db = schema::open_to_write(path, true, self.limits.steps)?;
        if let Err(error) = salvage(&bad, &db, self.limits.salvage) {
            log::warn!("not everything was saved: {}", schema::reason(&error));
        }
        self.begin(path, db)?;
        self.shared.status.lock().replaced = Some(now);
        Ok(())
    }
}

/// The damaged files that were set aside, with the time at which that happened.
pub(super) fn bad_files(path: &Path) -> Vec<(i64, PathBuf)> {
    let (Some(folder), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Vec::new();
    };
    let begin = format!("{}.bad-", stem.to_string_lossy());
    let entries = folder.read_dir().into_iter().flatten().flatten();
    let bad = entries.filter_map(|entry| {
        let name = entry.file_name();
        let time = name.to_str()?.strip_prefix(&begin)?.strip_suffix(".db")?;
        Some((time.parse().ok()?, entry.path()))
    });
    bad.collect()
}

/// Copies all rows that can be read: from the first one up to the damage, and then from the last one
/// down to it.
fn salvage(bad: &Path, db: &Connection, at_most: Duration) -> Sql<()> {
    let end = Instant::now() + at_most;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let bad = Connection::open_with_flags(bad, flags)?;
    // This has to come first. Otherwise SQLite reads nothing from a file that is shorter than it
    // should be, or in which it does not understand one of the tables.
    bad.execute_batch("PRAGMA writable_schema = ON; PRAGMA trusted_schema = OFF;")?;
    let change = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    for key in ["created", "clock_ok", "clock_ahead", "clock_behind"] {
        if let Ok(Some(value)) = note::<i64>(&bad, key) {
            set_note(&change, key, value)?;
        }
    }
    for (table, key, condition) in TABLES {
        for direction in ["ASC", "DESC"] {
            let rows = format!(
                "SELECT * FROM {table} WHERE {key} BETWEEN 0 AND 1 << 40 AND {condition}
                 ORDER BY {key} {direction}"
            );
            if copy(&bad, &rows, &change, table, end)? {
                break;
            }
        }
    }
    change.commit()
}

/// Whether it came to the end of the rows. An error is one of the new file.
fn copy(bad: &Connection, rows: &str, db: &Connection, table: &str, end: Instant) -> Sql<bool> {
    let Ok(mut rows) = bad.prepare(rows) else {
        return Ok(false);
    };
    let count = rows.column_count();
    let Ok(mut rows) = rows.query(()) else {
        return Ok(false);
    };
    let places = vec!["?"; count].join(", ");
    let mut insert = db.prepare(&format!("INSERT OR IGNORE INTO {table} VALUES ({places})"))?;
    while Instant::now() < end {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(true),
            Err(_) => return Ok(false),
        };
        for place in 0..count {
            let Ok(value) = row.get_ref(place) else {
                return Ok(false);
            };
            insert.raw_bind_parameter(place + 1, value)?;
        }
        match insert.raw_execute() {
            Ok(_) => {}
            // It has no name, or a value of the wrong kind.
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}
