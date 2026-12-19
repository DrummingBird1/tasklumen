//! What the page App history shows (`system-pages.md` 2.1): what each app used over whole days,
//! the largest first, and since when anything is known.
//!
//! The store keeps its days in UTC, so a day here runs from midnight UTC.

use tasklumen_core::{
    history::{AppHistory, Erasing, TimeRange},
    model::AppKind,
};
use tasklumen_i18n::{Texts, Value};

use crate::details::Cell;

/// The ranges of the page, in days: Today, 7 days, 30 days.
pub(crate) const RANGES: [u32; 3] = [1, 7, 30];
/// So many apps have a row of their own. The others are added up in the last row.
const SHOWN: usize = 20;
const DAY: i64 = 24 * 60 * 60;

/// The question for the page, and what came back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    /// One of [`RANGES`].
    pub(crate) days: u32,
    /// A question is due, as soon as the time of the PC is known.
    pub(crate) wanted: bool,
    /// Counts the questions, so that an old answer is not taken for the newest.
    pub(crate) asked: u64,
    /// When the last question was asked, by the clock of the source.
    pub(crate) asked_at: Option<i64>,
    /// The answer to the newest question. `None` until it comes.
    pub(crate) answer: Option<AppHistory>,
    /// How the last deletion stood at the last question: when it is done, the page asks again.
    pub(crate) erasing: Erasing,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            days: 7,
            wanted: false,
            asked: 0,
            asked_at: None,
            answer: None,
            erasing: Erasing::None,
        }
    }
}

/// The whole days that the range shows: today, and the days before it.
pub(crate) fn range(days: u32, now: i64) -> TimeRange {
    let today = now.div_euclid(DAY) * DAY;
    TimeRange {
        start: today - (i64::from(days.max(1)) - 1) * DAY,
        end: today + DAY,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) name: String,
    /// Hours and minutes: "1:05".
    pub(crate) cpu: String,
    /// Of the app that used the most, from 0 to 1, for the ruler.
    pub(crate) share: f32,
    pub(crate) io: String,
    pub(crate) net: Cell,
    /// The sum of all that have no row of their own: drawn in `ink-2`.
    pub(crate) rest: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    /// The ranges, with their names and whether each is chosen.
    pub(crate) ranges: Vec<(u32, String, bool)>,
    /// "42 apps", under the name in the head. Empty while there are no rows.
    pub(crate) count: String,
    pub(crate) rows: Vec<Row>,
    /// Instead of rows: nothing was recorded, or the history is off. While the answer is on its
    /// way, there are neither rows nor a note.
    pub(crate) note: Option<String>,
    /// Under the rows: the network was measured only for a part of the time.
    pub(crate) net_note: Option<String>,
    /// Under the rows: since when anything is known. It follows the longest range, not the chosen.
    pub(crate) since: Option<String>,
    /// Whether "Clear history" can do anything.
    pub(crate) can_clear: bool,
}

fn text(texts: &Texts, id: &str, args: &[(&str, Value)]) -> String {
    texts.text(id, args).unwrap_or_else(|| id.to_owned())
}

fn count(texts: &Texts, id: &str, count: usize) -> String {
    text(texts, id, &[("count", Value::Number(count as f64))])
}

/// Hours and minutes, rounded to the minute.
pub(crate) fn hours(cpu_ms: u64) -> String {
    let minutes = (cpu_ms + 30_000) / 60_000;
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// The day of the month and the month, 1 to 12, of a time of this PC.
pub(crate) fn day_and_month(unix_s: i64, utc_offset_s: i64) -> (i64, i64) {
    let (_, month, day) = date(unix_s, utc_offset_s);
    (day, month)
}

/// The date there: year, month and day.
pub(crate) fn date(unix_s: i64, utc_offset_s: i64) -> (i64, i64, i64) {
    // The calendar of Howard Hinnant: days since 1970 to a date.
    let days = (unix_s + utc_offset_s).div_euclid(DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Totals of a part of the apps.
#[derive(Default)]
struct Sum {
    cpu_ms: u64,
    io: u64,
    /// `None`: none of them was measured.
    net: Option<u64>,
}

impl Sum {
    fn add(&mut self, total: &tasklumen_core::history::AppTotal) {
        self.cpu_ms += total.cpu_ms;
        self.io += total.io;
        if let Some(net) = total.net {
            *self.net.get_or_insert(0) += net.rx + net.tx;
        }
    }
}

pub(crate) fn page(asked: &Asked, keep: bool, utc_offset_s: i64, texts: &Texts) -> Shown {
    let units = texts.units();
    let ranges = RANGES
        .iter()
        .map(|&days| {
            let name = if days == 1 {
                text(texts, "history-today", &[])
            } else {
                text(
                    texts,
                    "settings-days",
                    &[("days", Value::Number(f64::from(days)))],
                )
            };
            (days, name, days == asked.days)
        })
        .collect();
    let mut shown = Shown {
        ranges,
        ..Shown::default()
    };
    if !keep {
        shown.note = Some(text(texts, "history-off", &[]));
        return shown;
    }
    let Some(answer) = &asked.answer else {
        return shown;
    };
    shown.since = answer.since.map(|since| {
        let (day, month) = day_and_month(since, utc_offset_s);
        text(
            texts,
            "history-since",
            &[
                ("day", Value::Text(day.to_string())),
                ("month", Value::Number(month as f64)),
            ],
        )
    });
    let mut apps: Vec<_> = answer
        .apps
        .iter()
        .filter(|total| total.kind != AppKind::Others)
        .collect();
    if apps.is_empty() {
        shown.note = Some(text(
            texts,
            "history-nothing",
            &[("days", Value::Number(f64::from(asked.days)))],
        ));
        return shown;
    }
    shown.can_clear = true;
    apps.sort_by(|a, b| b.cpu_ms.cmp(&a.cpu_ms).then_with(|| a.name.cmp(&b.name)));
    let largest = apps.first().map_or(0, |total| total.cpu_ms).max(1);
    let net = |sum: &Sum| match sum.net {
        Some(bytes) => Cell::value(units.bytes(bytes), bytes == 0),
        None => Cell::missing(text(texts, "history-no-net", &[])),
    };
    let row = |name: String, sum: &Sum, rest: bool| Row {
        name,
        cpu: hours(sum.cpu_ms),
        share: (sum.cpu_ms as f64 / largest as f64).min(1.) as f32,
        io: units.bytes(sum.io),
        net: net(sum),
        rest,
    };
    shown.count = count(texts, "history-apps", apps.len());
    let measured = apps.iter().filter(|total| total.net.is_some()).count();
    if measured > 0 && measured < apps.len() {
        shown.net_note = Some(text(texts, "history-net-part", &[]));
    }
    for total in apps.iter().take(SHOWN) {
        let mut sum = Sum::default();
        sum.add(total);
        shown.rows.push(row(total.name.to_string(), &sum, false));
    }
    // So that the column adds up, the rest comes in one row, with what no app has on its own.
    let more = apps.len().saturating_sub(SHOWN);
    let others: Vec<_> = answer
        .apps
        .iter()
        .filter(|total| total.kind == AppKind::Others)
        .collect();
    if more > 0 || !others.is_empty() {
        let mut sum = Sum::default();
        for total in apps.iter().skip(SHOWN).chain(&others) {
            sum.add(total);
        }
        shown
            .rows
            .push(row(count(texts, "history-more", more), &sum, true));
    }
    shown
}

#[cfg(test)]
mod tests;
