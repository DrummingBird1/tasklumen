//! The format of the file: how it is made, checked and converted.

use crate::StoreError;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
    types::{FromSql, ToSql},
};
use std::{path::Path, time::Duration};

pub(crate) type Sql<T> = rusqlite::Result<T>;

/// Each step leads from one version of the format to the next. The first one makes the tables in an
/// empty file.
pub(crate) type Steps = &'static [&'static str];

pub(crate) const STEPS: Steps = &[include_str!("schema/1.sql")];

/// "TLMN", in the header of the file.
const APPLICATION: i64 = 0x544C_4D4E;

/// For so long a connection waits until another one is done.
const PATIENCE: Duration = Duration::from_secs(2);

/// What a file says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// Also if somebody switched the PC off while it was being made.
    Empty,
    Older,
    Today,
    /// A database of another program, which must neither be changed nor deleted.
    Foreign,
}

/// Opens the file for questions. It never changes.
pub(crate) fn open_to_read(file: &Path, steps: Steps) -> Result<Connection, StoreError> {
    if file.metadata().is_err() {
        return Err(StoreError::NoFile);
    }
    let db = connect(file, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|error| reason(&error))?;
    match identify(&db, steps)? {
        Found::Today => Ok(db),
        Found::Older => Err(StoreError::Older),
        Found::Empty => Err(StoreError::NoFile),
        Found::Foreign => Err(StoreError::Failed("it belongs to another program".into())),
    }
}

/// `false` for a file that is no database at all. It counts as a damaged history.
pub(crate) fn is_foreign(file: &Path, steps: Steps) -> bool {
    let db = connect(file, OpenFlags::SQLITE_OPEN_READ_ONLY);
    db.is_ok_and(|db| identify(&db, steps) == Ok(Found::Foreign))
}

/// Opens the file of the running app, and makes it if there is none.
pub(crate) fn open_to_write(
    file: &Path,
    may_migrate: bool,
    steps: Steps,
) -> Result<Connection, StoreError> {
    // The first look changes nothing, because the file can belong to another version.
    match open_to_read(file, steps) {
        Ok(_) | Err(StoreError::NoFile) => {}
        Err(StoreError::Older) if may_migrate => {}
        Err(error) => return Err(error),
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
    let mut db = connect(file, flags).map_err(|error| reason(&error))?;
    prepare(&mut db, steps).map_err(|error| reason(&error))?;
    Ok(db)
}

fn connect(file: &Path, flags: OpenFlags) -> Sql<Connection> {
    // Every connection belongs to one thread at a time.
    let db = Connection::open_with_flags(file, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(PATIENCE)?;
    db.execute_batch(
        "PRAGMA trusted_schema = OFF;
         PRAGMA cache_size = -1024;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(db)
}

fn identify(db: &Connection, steps: Steps) -> Result<Found, StoreError> {
    let today = steps.len() as i64;
    let look = || -> Sql<(i64, i64, Vec<[String; 4]>)> {
        Ok((
            db.pragma_query_one(None, "user_version")?,
            db.pragma_query_one(None, "application_id")?,
            layout(db)?,
        ))
    };
    let (version, application, tables) = look().map_err(|error| reason(&error))?;
    if version == 0 && tables.is_empty() {
        return Ok(Found::Empty);
    }
    let expected = || {
        let db = Connection::open_in_memory()?;
        let mut done = steps.iter().take(version.max(0) as usize);
        done.try_for_each(|step| db.execute_batch(step))?;
        layout(&db)
    };
    let has_our_number = application == APPLICATION;
    let has_our_tables = tables == expected().map_err(|error| reason(&error))?;
    if !has_our_number && !has_our_tables {
        return Ok(Found::Foreign);
    }
    if has_our_number && version > today {
        return Err(StoreError::Newer);
    }
    // If only one of the two is wrong, the file is ours and something happened to it.
    if !has_our_number || !has_our_tables {
        return Err(StoreError::Damaged);
    }
    Ok(if version == today {
        Found::Today
    } else {
        Found::Older
    })
}

/// All columns of all tables, with their types.
fn layout(db: &Connection) -> Sql<Vec<[String; 4]>> {
    let mut columns = db.prepare(
        "SELECT t.name, c.name, c.type, c.\"notnull\" || c.pk
         FROM sqlite_schema t JOIN pragma_table_info(t.name) c
         WHERE t.type = 'table' AND t.name NOT LIKE 'sqlite_%'
         ORDER BY t.name, c.cid",
    )?;
    let columns = columns.query_map((), |row| {
        Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
    })?;
    columns.collect()
}

fn prepare(db: &mut Connection, steps: Steps) -> Sql<()> {
    let version: i64 = db.pragma_query_one(None, "user_version")?;
    if version == 0 {
        // These count only before the first table.
        db.execute_batch(
            "PRAGMA page_size = 4096;
             PRAGMA auto_vacuum = INCREMENTAL;",
        )?;
        db.pragma_update(None, "application_id", APPLICATION)?;
        db.execute_batch("PRAGMA journal_mode = WAL;")?;
    }
    // For wal_autocheckpoint see `shorten_log`.
    db.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA journal_size_limit = 4194304;
         PRAGMA wal_autocheckpoint = 0;
         PRAGMA secure_delete = FAST;
         PRAGMA foreign_keys = ON;",
    )?;
    for (number, step) in (1_i64..).zip(steps) {
        let change = Transaction::new(db, TransactionBehavior::Immediate)?;
        let version: i64 = change.pragma_query_one(None, "user_version")?;
        if version < number {
            change.execute_batch(step)?;
            change.pragma_update(None, "user_version", number)?;
            change.commit()?;
        }
    }
    Ok(())
}

/// Looks at every page of the file, if that is due: after an end in the middle of something, and
/// once a week.
pub(crate) fn check_if_due(
    db: &Connection,
    after_crash: bool,
    second: i64,
) -> Result<(), StoreError> {
    const WEEK: u64 = 7 * 24 * 60 * 60;
    let check = || -> Sql<bool> {
        let last: Option<i64> = note(db, "last_check")?;
        if !after_crash && last.is_some_and(|last| last.abs_diff(second) < WEEK) {
            return Ok(true);
        }
        let answer: String = db.query_row("PRAGMA quick_check(1)", (), |row| row.get(0))?;
        set_note(db, "last_check", second)?;
        Ok(answer == "ok")
    };
    match check() {
        Ok(true) => Ok(()),
        Ok(false) => Err(StoreError::Damaged),
        Err(error) => Err(reason(&error)),
    }
}

/// Copies the log into the file if it is long. SQLite can do that by itself, but at the end of a
/// transaction, and then everybody with a question waits for the disk too.
pub(crate) fn shorten_log(db: &Connection) -> Sql<()> {
    const LONG: i64 = 1000;
    let (pages, copied): (i64, i64) = db.query_row("PRAGMA wal_checkpoint(NOOP)", (), |row| {
        Ok((row.get(1)?, row.get(2)?))
    })?;
    if pages >= LONG && copied < pages {
        db.query_row("PRAGMA wal_checkpoint(PASSIVE)", (), |_| Ok(()))?;
    }
    Ok(())
}

/// Copies the log into the file and empties it, so that nothing of an older state is left. `false`:
/// somebody still reads an older state.
pub(crate) fn empty_log(db: &Connection) -> Sql<bool> {
    // Who reads for longer than that can go on reading. It is tried again later.
    db.busy_timeout(Duration::from_millis(200))?;
    let is_busy = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", (), |row| row.get(0));
    db.busy_timeout(PATIENCE)?;
    is_busy.map(|is_busy: bool| !is_busy)
}

/// Cuts off the pages that no row needs. They can still contain what was deleted.
pub(crate) fn shrink(db: &Connection) -> Sql<()> {
    // Each row stands for one page that was cut off.
    let mut pages = db.prepare("PRAGMA incremental_vacuum")?;
    let mut pages = pages.query(())?;
    while pages.next()?.is_some() {}
    Ok(())
}

/// Reads a value from the table `meta`.
pub(crate) fn note<T: FromSql>(db: &Connection, key: &str) -> Sql<Option<T>> {
    let mut notes = db.prepare("SELECT v FROM meta WHERE k = ?1 AND v IS NOT NULL")?;
    notes.query_row([key], |row| row.get(0)).optional()
}

pub(crate) fn set_note(db: &Connection, key: &str, value: impl ToSql) -> Sql<()> {
    let mut notes = db.prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)")?;
    notes.execute((key, value))?;
    Ok(())
}

/// Whether SQLite says that the file itself is broken.
pub(crate) fn is_damage(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

pub(crate) fn reason(error: &rusqlite::Error) -> StoreError {
    if is_damage(error) {
        return StoreError::Damaged;
    }
    // The longer text of SQLite can contain the path of the file.
    let why = match error.sqlite_error() {
        Some(error) => error.to_string(),
        None => error.to_string(),
    };
    StoreError::Failed(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_new_file_has_the_format_of_today() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        assert_eq!(open_to_read(&file, STEPS).err(), Some(StoreError::NoFile));
        assert!(!file.exists());
        let db = open_to_write(&file, false, STEPS).unwrap();
        let text = |name| db.pragma_query_one::<String>(None, name).unwrap();
        let number = |name| db.pragma_query_one::<i64>(None, name).unwrap();
        assert_eq!(text("journal_mode"), "wal");
        assert_eq!((number("page_size"), number("auto_vacuum")), (4096, 2));
        assert_eq!((number("secure_delete"), number("synchronous")), (2, 1));
        assert_eq!((number("foreign_keys"), number("trusted_schema")), (1, 0));
        set_note(&db, "created", 5).unwrap();
        assert_eq!(note(&db, "created").unwrap(), Some(5));
        assert_eq!(note::<i64>(&db, "clock_ok").unwrap(), None);
        let reader = open_to_read(&file, STEPS).unwrap();
        assert_eq!(note(&reader, "created").unwrap(), Some(5));
        assert!(set_note(&reader, "created", 6).is_err());
    }

    #[test]
    fn another_file_is_not_taken_for_a_history() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        let is_foreign = || is_foreign(&file, STEPS);
        assert!(!is_foreign());
        let other = Connection::open(&file).unwrap();
        other
            .execute_batch("CREATE TABLE app (id INTEGER);")
            .unwrap();
        drop(other);
        assert!(is_foreign());
        let before = fs::read(&file).unwrap();
        for may_migrate in [false, true] {
            let result = open_to_write(&file, may_migrate, STEPS);
            assert!(matches!(result, Err(StoreError::Failed(_))));
        }
        assert_eq!(fs::read(&file).unwrap(), before);

        fs::write(&file, "This is a text and no database at all.".repeat(40)).unwrap();
        assert_eq!(open_to_read(&file, STEPS).err(), Some(StoreError::Damaged));
        assert!(!is_foreign());
        // A history in which something is wrong.
        fs::remove_file(&file).unwrap();
        let db = open_to_write(&file, false, STEPS).unwrap();
        for (number, right) in [("application_id", APPLICATION), ("user_version", 1)] {
            db.pragma_update(None, number, 0).unwrap();
            assert_eq!(open_to_read(&file, STEPS).err(), Some(StoreError::Damaged));
            assert!(!is_foreign());
            db.pragma_update(None, number, right).unwrap();
        }
        db.execute_batch("ALTER TABLE sys_1m DROP COLUMN gpu;")
            .unwrap();
        drop(db);
        assert_eq!(open_to_read(&file, STEPS).err(), Some(StoreError::Damaged));
        assert!(!is_foreign());
    }

    #[test]
    fn the_log_stays_short_and_the_file_gives_pages_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        let db = open_to_write(&file, false, STEPS).unwrap();
        let log = folder.path().join("history.db-wal");
        let length = |file: &Path| file.metadata().unwrap().len();
        for slot in 0..1200 {
            let row = "INSERT INTO sys_1s VALUES (?1, 0, 1, zeroblob(4000))";
            db.execute(row, [slot]).unwrap();
            shorten_log(&db).unwrap();
        }
        assert!(length(&log) < 8 << 20, "{}", length(&log));
        assert!(length(&file) > 2 << 20);
        db.execute_batch("DELETE FROM sys_1s;").unwrap();
        shrink(&db).unwrap();
        // Somebody still needs the rows.
        let reader = open_to_read(&file, STEPS).unwrap();
        let reading = reader.unchecked_transaction().unwrap();
        let rows = "SELECT count(*) FROM sys_1s";
        let count = || {
            reading
                .query_row(rows, (), |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(count(), 0);
        db.execute("INSERT INTO sys_1s VALUES (1, 0, 1, x'00')", ())
            .unwrap();
        assert!(!empty_log(&db).unwrap());
        assert_eq!(count(), 0);
        drop(reading);
        assert!(empty_log(&db).unwrap());
        assert_eq!(length(&log), 0);
        assert!(length(&file) < 300 << 10, "{}", length(&file));
    }

    #[test]
    fn a_file_that_was_not_finished_is_made_again() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        fs::write(&file, "").unwrap();
        assert_eq!(open_to_read(&file, STEPS).err(), Some(StoreError::NoFile));
        let half = Connection::open(&file).unwrap();
        half.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        drop(half);
        open_to_write(&file, false, STEPS).unwrap();
        open_to_read(&file, STEPS).unwrap();
    }
}
