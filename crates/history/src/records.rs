//! The rows that are no buckets: the totals of the days, the headlines and the times of recording.

use crate::{
    names::{AppFacts, SECONDS_OF_DAY},
    schema::Sql,
    store::PcFacts,
};
use rusqlite::{Connection, OptionalExtension, Row};
use tasklumen_core::{
    history::{AppTotal, MemStore, NetTotal, StoredVerdict, TimeRange, UserMark},
    model::{AppKind, SignalId},
    rules::{RuleId, VariantId},
};

const KIB: u64 = 1024;

/// Adds to what the file has about this app and this day.
pub(crate) fn add_day(db: &Connection, start: i64, app_id: i64, total: &AppTotal) -> Sql<()> {
    let mut day = db.prepare(
        "INSERT INTO app_day VALUES (?1, ?2, max(?3, 1), ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (day, app_id) DO UPDATE SET
           cov = min(cov + ?3, 86400),
           cpu_ms = cpu_ms + ?4,
           io_kib = io_kib + ?5,
           net_cov = min(net_cov + ?6, 86400),
           rx_kib = coalesce(rx_kib + ?7, rx_kib, ?7),
           tx_kib = coalesce(tx_kib + ?8, tx_kib, ?8),
           metered_kib = coalesce(metered_kib + ?9, metered_kib, ?9)",
    )?;
    let kib = |bytes: u64| whole(bytes / KIB);
    day.execute((
        start.div_euclid(SECONDS_OF_DAY),
        app_id,
        total.cov_s,
        whole(total.cpu_ms),
        kib(total.io),
        total.net.map_or(0, |net| net.cov_s),
        total.net.map(|net| kib(net.rx)),
        total.net.map(|net| kib(net.tx)),
        total.net.map(|net| kib(net.metered)),
    ))?;
    Ok(())
}

/// SQLite has no larger numbers.
fn whole(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// The totals of every day that touches this time.
pub(crate) fn days(db: &Connection, range: TimeRange) -> Sql<Vec<AppTotal>> {
    let mut rows = db.prepare(
        "SELECT key, name, publisher, kind,
                cov, cpu_ms, io_kib, net_cov, rx_kib, tx_kib, metered_kib
         FROM app_day JOIN app ON app.id = app_id
         WHERE day > ?1 AND day < ?2",
    )?;
    let (after, before) = days_around(range);
    let mut rows = rows.query((after, before))?;
    let mut totals = Vec::new();
    while let Some(row) = rows.next()? {
        totals.extend(read_day(row)?);
    }
    Ok(totals)
}

/// The numbers of the days before and after those that touch this time.
pub(crate) fn days_around(range: TimeRange) -> (i64, i64) {
    let last = range.end.saturating_sub(1).div_euclid(SECONDS_OF_DAY);
    (range.start.div_euclid(SECONDS_OF_DAY) - 1, last + 1)
}

fn read_day(row: &Row<'_>) -> Sql<Option<AppTotal>> {
    let Some(app) = AppFacts::read(row, 0)? else {
        return Ok(None);
    };
    let number = |place: usize| -> Sql<u64> {
        let number: Option<i64> = row.get(place)?;
        Ok(number.unwrap_or(0).max(0) as u64)
    };
    let bytes = |place: usize| Ok::<_, rusqlite::Error>(number(place)?.saturating_mul(KIB));
    let seconds = |place: usize| Ok::<_, rusqlite::Error>(number(place)?.min(86_400) as u32);
    let net = NetTotal {
        cov_s: seconds(7)?,
        rx: bytes(8)?,
        tx: bytes(9)?,
        metered: bytes(10)?,
    };
    Ok(Some(AppTotal {
        key: app.key,
        name: app.name,
        kind: app.kind.unwrap_or(AppKind::App),
        publisher: app.publisher,
        cov_s: seconds(4)?,
        cpu_ms: number(5)?,
        io: bytes(6)?,
        net: (net.cov_s > 0).then_some(net),
    }))
}

/// Writes a headline, or replaces it.
pub(crate) fn write_verdict(
    db: &Connection,
    id: i64,
    app_id: Option<i64>,
    verdict: &StoredVerdict,
) -> Sql<()> {
    let args = serde_json::to_string(&verdict.args)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
    let mut row = db.prepare(
        "INSERT OR REPLACE INTO verdict (id, t_start, t_end, rule, variant, app_id, score, args, user)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    row.execute((
        id,
        verdict.t_start,
        verdict.t_end,
        verdict.rule.map_or(0, RuleId::number),
        verdict.variant.number(),
        app_id,
        (f64::from(verdict.score) * 10.).round() as i64,
        args,
        verdict.user.map_or(0, UserMark::number),
    ))?;
    Ok(())
}

/// The headlines that can have a part in this time, with their ids. One without an end was there
/// until the end of the recording, so whoever asks has to look closer.
pub(crate) fn verdicts(db: &Connection, range: TimeRange) -> Sql<Vec<(i64, StoredVerdict)>> {
    let mut rows = db.prepare(
        "SELECT v.id, t_start, t_end, rule, variant, score, args, user,
                key, name, publisher, kind
         FROM verdict v LEFT JOIN app ON app.id = app_id
         WHERE t_start < ?2 AND (t_end IS NULL OR t_end >= ?1)
         ORDER BY t_start, v.id",
    )?;
    let mut rows = rows.query((range.start, range.end))?;
    let mut verdicts = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(verdict) = read_verdict(row)? {
            verdicts.push((row.get(0)?, verdict));
        }
    }
    Ok(verdicts)
}

/// `None` if this version does not know the rule or the sentence.
fn read_verdict(row: &Row<'_>) -> Sql<Option<StoredVerdict>> {
    let number = |place: usize| -> Sql<u16> {
        let number: i64 = row.get(place)?;
        Ok(u16::try_from(number).unwrap_or(u16::MAX))
    };
    let (rule, args): (u16, String) = (number(3)?, row.get(6)?);
    let has_app = row.get::<_, Option<String>>(8)?.is_some();
    let app = if has_app {
        AppFacts::read(row, 8)?
    } else {
        None
    };
    let (Some(variant), Ok(args)) = (
        VariantId::from_number(number(4)?),
        serde_json::from_str(&args),
    ) else {
        return Ok(None);
    };
    let known = RuleId::from_number(rule);
    if known.is_none() && rule != 0 {
        return Ok(None);
    }
    Ok(Some(StoredVerdict {
        t_start: row.get(1)?,
        t_end: row.get(2)?,
        rule: known,
        variant,
        app: app.map(|app| (app.key, app.name)),
        args,
        score: (row.get::<_, i64>(5)? as f64 / 10.) as f32,
        user: u8::try_from(number(7)?)
            .ok()
            .and_then(UserMark::from_number),
    }))
}

/// A time of recording without an interruption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Session {
    pub(crate) time: TimeRange,
    /// A number of the core: why it did not go on from the one before.
    pub(crate) began: i64,
    pub(crate) os_start: Option<i64>,
    pub(crate) quit: bool,
    missing: Vec<&'static str>,
}

impl Session {
    /// Those that are in memory, with the numbers that they have there.
    pub(crate) fn recorded(memory: &MemStore) -> Vec<(u64, Self)> {
        let stretches = memory.numbered_stretches().into_iter();
        let sessions = stretches.map(|(number, stretch)| {
            let session = Self {
                time: TimeRange {
                    start: stretch.start,
                    end: stretch.end,
                },
                began: stretch.began as i64,
                os_start: stretch.windows_started,
                quit: stretch.quit,
                missing: stretch.missing.into_iter().map(SignalId::name).collect(),
            };
            (number, session)
        });
        sessions.collect()
    }

    /// Writes it, or replaces it.
    pub(crate) fn write(&self, db: &Connection, id: i64, pc: &PcFacts) -> Sql<()> {
        let missing = serde_json::to_string(&self.missing)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let mut row = db.prepare(
            "INSERT OR REPLACE INTO session
               (id, t_start, t_end, os_build, ram_mib, cpus, missing, began, os_start, quit)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        row.execute((
            id,
            self.time.start,
            self.time.end,
            pc.os_build,
            pc.ram_mib,
            pc.cpus,
            missing,
            self.began,
            self.os_start,
            self.quit,
        ))?;
        Ok(())
    }
}

/// All times of recording, in the order in which they were recorded. That is not always the order
/// of their times, because a clock can be set back.
pub(crate) fn sessions(db: &Connection) -> Sql<Vec<(i64, Session)>> {
    let mut rows = db.prepare(
        "SELECT id, t_start, coalesce(t_end, t_start), began, os_start, quit
         FROM session ORDER BY id",
    )?;
    let rows = rows.query_map((), |row| {
        let session = Session {
            time: TimeRange {
                start: row.get(1)?,
                end: row.get(2)?,
            },
            began: row.get(3)?,
            os_start: row.get(4)?,
            quit: row.get(5)?,
            missing: Vec::new(),
        };
        Ok((row.get(0)?, session))
    })?;
    rows.collect()
}

/// The end of the newest time of recording.
pub(crate) fn recorded_until(db: &Connection) -> Sql<Option<i64>> {
    let mut end = db.prepare("SELECT t_end FROM session ORDER BY id DESC LIMIT 1")?;
    let end = end.query_row((), |row| row.get::<_, Option<i64>>(0));
    // The end is the first second in which nothing was recorded.
    Ok(end.optional()?.flatten().map(|end| end - 1))
}
