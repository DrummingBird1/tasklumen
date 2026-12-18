//! What was measured, as rows of the file and as parts in memory.

use crate::{
    block::{self, MINUTE},
    names::{self, AppFacts, OTHERS},
    schema::Sql,
};
use rusqlite::{Connection, Row, Statement, params_from_iter};
use std::collections::{BTreeMap, HashMap};
use tasklumen_core::{
    history::{Downsampler, TimeRange},
    model::{AppKey, AppKind},
};

/// What was measured in one bucket.
pub(crate) type Part = <Downsampler as Iterator>::Item;

/// What one app used in it.
pub(crate) type AppRow = <Part as IntoIterator>::Item;

/// The tables of one tier.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tables {
    /// The length of a bucket.
    pub(crate) step_s: u32,
    pub(crate) pc: &'static str,
    pub(crate) apps: &'static str,
}

/// All but the finest tier, which has blocks in a table of its own.
pub(crate) const TABLES: [Tables; 3] = [
    Tables {
        step_s: 10,
        pc: "sys_10s",
        apps: "app_10s",
    },
    Tables {
        step_s: 60,
        pc: "sys_1m",
        apps: "app_1m",
    },
    Tables {
        step_s: 300,
        pc: "sys_5m",
        apps: "app_5m",
    },
];

/// Which rows of apps a question needs.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Apps<'a> {
    None,
    /// This app and the sum of all others. From the given time on all apps, because what is in
    /// memory is added to those buckets.
    One(&'a AppKey, i64),
    All,
}

/// The buckets of one tier that touch this time, the oldest first.
pub(crate) fn parts(
    db: &Connection,
    step_s: u32,
    range: TimeRange,
    apps: Apps<'_>,
) -> Sql<BTreeMap<i64, Part>> {
    let Some(tables) = TABLES.iter().find(|tables| tables.step_s == step_s) else {
        return seconds(db, range);
    };
    let after = range.start.saturating_sub(step_s.into());
    let mut parts = BTreeMap::new();
    let mut rows = db.prepare(&format!(
        "SELECT t, cov, {} FROM {} WHERE t > ?1 AND t < ?2",
        pc_columns(),
        tables.pc
    ))?;
    let mut rows = rows.query((after, range.end))?;
    while let Some(row) = rows.next()? {
        let part = read_pc(row, step_s)?;
        parts.insert(part.t, part);
    }

    let (one, all_from) = match apps {
        Apps::None => return Ok(parts),
        Apps::All => (OTHERS, i64::MIN),
        Apps::One(key, all_from) => (names::id_of(db, key)?.unwrap_or(OTHERS), all_from),
    };
    let blank = blank_rows(db)?;
    let mut rows = db.prepare(&format!(
        "SELECT t, cov, app_id, {} FROM {}
         WHERE t > ?1 AND t < ?2 AND (t >= ?3 OR app_id IN (?4, {OTHERS}))",
        app_columns(),
        tables.apps
    ))?;
    let mut rows = rows.query((after, range.end, all_from, one))?;
    while let Some(row) = rows.next()? {
        let t = row.get(0)?;
        let part = parts.entry(t).or_insert_with(|| Part::new(step_s, t));
        read_app(row, &blank, part)?;
    }
    Ok(parts)
}

/// The same for the finest tier.
fn seconds(db: &Connection, range: TimeRange) -> Sql<BTreeMap<i64, Part>> {
    let mut blocks = db.prepare("SELECT t, fmt, data FROM sys_1s WHERE t > ?1 AND t < ?2")?;
    let mut blocks = blocks.query((range.start.saturating_sub(MINUTE), range.end))?;
    let mut parts = BTreeMap::new();
    while let Some(row) = blocks.next()? {
        let (minute, format): (i64, i64) = (row.get(0)?, row.get(1)?);
        // A damaged block is a gap of a minute. That is no reason to give up the whole file.
        if format == block::FORMAT
            && let Some(seconds) = block::unpack(minute, row.get_ref(2)?.as_blob()?)
        {
            let inside = seconds.into_iter().filter(|part| part.touches(range));
            parts.extend(inside.map(|part| (part.t, part)));
        }
    }
    Ok(parts)
}

/// Adds these seconds to the block of their minute, which can have some of the time before a restart.
pub(crate) fn write_seconds(db: &Connection, minute: i64, seconds: &[&Part]) -> Sql<()> {
    let whole = TimeRange {
        start: minute,
        end: minute.saturating_add(MINUTE),
    };
    let mut all = self::seconds(db, whole)?;
    all.extend(seconds.iter().map(|part| (part.t, Part::clone(part))));
    let mut block = db.prepare("INSERT OR REPLACE INTO sys_1s VALUES (?1, ?2, ?3, ?4)")?;
    // After an hour the slot belongs to another minute.
    let slot = minute.div_euclid(MINUTE).rem_euclid(60);
    block.execute((slot, minute, block::FORMAT, block::pack(minute, &all)))?;
    Ok(())
}

/// The statements for single buckets of one tier, for the time of a transaction.
pub(crate) struct Tier<'db> {
    step_s: u32,
    read: Statement<'db>,
    read_apps: Statement<'db>,
    write: Statement<'db>,
    clear_apps: Statement<'db>,
    write_app: Statement<'db>,
}

impl<'db> Tier<'db> {
    pub(crate) fn new(db: &'db Connection, tables: &Tables) -> Sql<Self> {
        let Tables { step_s, pc, apps } = *tables;
        let (columns, app_columns) = (pc_columns(), app_columns());
        let places = |count| vec!["?"; count].join(", ");
        let places_pc = places(2 + Part::COLUMNS.len());
        let places_app = places(3 + Part::APP_COLUMNS.len());
        let prepare = |sql: String| db.prepare(&sql);
        Ok(Self {
            step_s,
            read: prepare(format!("SELECT t, cov, {columns} FROM {pc} WHERE t = ?1"))?,
            read_apps: prepare(format!(
                "SELECT t, cov, app_id, {app_columns} FROM {apps} WHERE t = ?1"
            ))?,
            write: prepare(format!(
                "INSERT OR REPLACE INTO {pc} (t, cov, {columns}) VALUES ({places_pc})"
            ))?,
            clear_apps: prepare(format!("DELETE FROM {apps} WHERE t = ?1"))?,
            write_app: prepare(format!(
                "INSERT INTO {apps} (t, cov, app_id, {app_columns}) VALUES ({places_app})"
            ))?,
        })
    }

    pub(crate) fn read(&mut self, t: i64, blank: &HashMap<i64, AppRow>) -> Sql<Option<Part>> {
        let mut part = None;
        let mut rows = self.read.query([t])?;
        if let Some(row) = rows.next()? {
            part = Some(read_pc(row, self.step_s)?);
        }
        let mut rows = self.read_apps.query([t])?;
        while let Some(row) = rows.next()? {
            let part = part.get_or_insert_with(|| Part::new(self.step_s, t));
            read_app(row, blank, part)?;
        }
        Ok(part)
    }

    /// Replaces the whole bucket. `id_of` knows the number of an app.
    pub(crate) fn write(
        &mut self,
        part: &Part,
        mut id_of: impl FnMut(Option<AppFacts>) -> Sql<i64>,
    ) -> Sql<()> {
        if part.cov_ms > 0 {
            let first = [Some(part.t), Some(part.cov_s().into())];
            let numbers = Part::COLUMNS.iter();
            let numbers =
                numbers.map(|column| part.get(*column).map(|value| column.to_number(value)));
            let values = first.into_iter().chain(numbers);
            self.write.execute(params_from_iter(values))?;
        }
        self.clear_apps.execute([part.t])?;
        for row in &part.apps {
            let id = id_of(AppFacts::of_row(row))?;
            let first = [Some(part.t), Some(part.apps_cov_s().into()), Some(id)];
            let numbers = Part::APP_COLUMNS.iter();
            let numbers =
                numbers.map(|column| row.get(*column).map(|value| column.to_number(value)));
            let values = first.into_iter().chain(numbers);
            self.write_app.execute(params_from_iter(values))?;
        }
        Ok(())
    }
}

/// A row without values for each app of the file, by its number.
pub(crate) fn blank_rows(db: &Connection) -> Sql<HashMap<i64, AppRow>> {
    let names = names::names(db)?.into_iter();
    let blank = names.map(|(id, app)| {
        let kind = app.kind.unwrap_or(AppKind::App);
        (id, Part::app_row(app.key, app.name, app.publisher, kind))
    });
    Ok(blank.collect())
}

fn read_pc(row: &Row<'_>, step_s: u32) -> Sql<Part> {
    let mut part = Part::new(step_s, row.get(0)?);
    part.cov_ms = milliseconds(row.get(1)?, step_s);
    for (place, column) in (2..).zip(Part::COLUMNS) {
        let number: Option<i64> = row.get(place)?;
        part.set(*column, number.and_then(|number| column.value_of(number)));
    }
    Ok(part)
}

/// Adds a row of an app to its bucket.
fn read_app(row: &Row<'_>, blank: &HashMap<i64, AppRow>, part: &mut Part) -> Sql<()> {
    part.apps_cov_ms = milliseconds(row.get(1)?, part.step_s);
    if let Some(blank) = blank.get(&row.get(2)?) {
        let mut app = blank.clone();
        for (place, column) in (3..).zip(Part::APP_COLUMNS) {
            let number: Option<i64> = row.get(place)?;
            app.set(*column, number.and_then(|number| column.value_of(number)));
        }
        part.apps.push(app);
    }
    Ok(())
}

fn milliseconds(seconds: i64, step_s: u32) -> u32 {
    seconds.clamp(0, step_s.into()) as u32 * 1000
}

fn pc_columns() -> String {
    let names: Vec<_> = Part::COLUMNS.iter().map(|column| column.name()).collect();
    names.join(", ")
}

fn app_columns() -> String {
    let names = Part::APP_COLUMNS.iter().map(|column| column.name());
    names.collect::<Vec<_>>().join(", ")
}
