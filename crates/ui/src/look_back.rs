//! What the page Look back shows (`system-surfaces.md` 2.2, `proof.md` 7 and 8): how close the PC
//! came to slow in each part of a time, what slowed it down then, and what Tasklumen said about the
//! finding that is chosen. All of it is made again from what the history stored, in the language of
//! today. Only whether the app of a finding still runs is known from now.

use tasklumen_core::{
    history::{Bucket, Erasing, GapKind, LookBack, StoredVerdict, TimeRange},
    model::{GroupId, Snapshot, Title},
    rules::{Arg, ArgName, Args, RuleId, Thresholds, VariantId},
};
use tasklumen_i18n::{Sentence, Texts, Value};

use crate::app_history::day_and_month;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The top of the picture: a higher strain is cut there. The line is at 1 (`proof.md` 7).
pub(crate) const TOP: f32 = 1.25;

/// From this length on, a gap is also a row of the list.
const LISTED_GAP_S: i64 = 5 * MINUTE;

/// One choice of time, with the length of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) span_s: i64,
    pub(crate) column_s: i64,
    /// The title for it.
    title: &'static str,
    /// The distance of the ticks under the picture, in the time of this PC.
    tick_s: i64,
}

pub(crate) const RANGES: [Range; 4] = [
    Range {
        span_s: HOUR,
        column_s: MINUTE,
        title: "look-title-hour",
        tick_s: 15 * MINUTE,
    },
    Range {
        span_s: DAY,
        column_s: 20 * MINUTE,
        title: "look-title-day",
        tick_s: 6 * HOUR,
    },
    Range {
        span_s: 7 * DAY,
        column_s: 2 * HOUR,
        title: "look-title-week",
        tick_s: DAY,
    },
    Range {
        span_s: 30 * DAY,
        column_s: 8 * HOUR,
        title: "look-title-month",
        tick_s: 7 * DAY,
    },
];

/// 24 hours, as the page opens.
const FIRST_RANGE: usize = 1;

impl Range {
    pub(crate) fn columns(self) -> usize {
        (self.span_s / self.column_s) as usize
    }

    /// The time of the picture, in whole columns of the time of this PC. The newest column holds
    /// the last whole minute.
    pub(crate) fn time(self, now: i64, utc_offset_s: i64) -> TimeRange {
        let local = now - MINUTE + utc_offset_s;
        let end = local.div_euclid(self.column_s) * self.column_s + self.column_s - utc_offset_s;
        TimeRange {
            start: end - self.span_s,
            end,
        }
    }
}

/// The question for the page, and what came back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    /// One of [`RANGES`].
    pub(crate) range: usize,
    /// A question is due, as soon as the time of the PC is known.
    pub(crate) wanted: bool,
    /// Counts the questions, so that an old answer is not taken for the newest.
    pub(crate) asked: u64,
    /// When the last question was asked, by the clock of the source.
    pub(crate) asked_at: Option<i64>,
    /// The time that the newest answer is about, and the answer. `None` until it comes.
    pub(crate) answer: Option<(TimeRange, LookBack)>,
    /// How the last deletion stood at the last question: when it is done, the page asks again.
    pub(crate) erasing: Erasing,
    /// The chosen finding, by its beginning. `None`: the newest.
    pub(crate) chosen: Option<i64>,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            range: FIRST_RANGE,
            wanted: false,
            asked: 0,
            asked_at: None,
            answer: None,
            erasing: Erasing::None,
            chosen: None,
        }
    }
}

/// One column of the picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Column {
    /// From 0 to 1 of the picture, whose top is [`TOP`]. `None`: nothing was measured.
    pub(crate) height: Option<f32>,
    /// At or above the line: drawn in `column`, the others in `column-2`.
    pub(crate) above: bool,
    /// The newest finding that began in it, by its beginning: a click chooses it.
    pub(crate) finding: Option<i64>,
}

/// Columns in a row without anything measured, with the words for them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hole {
    pub(crate) first: usize,
    pub(crate) count: usize,
    pub(crate) words: String,
}

/// A row of the list, the newest first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    /// "Today", "Yesterday" or a date.
    Day(String),
    Finding {
        /// Its beginning, so that a click can choose it.
        at: i64,
        time: String,
        title: String,
        length: String,
        chosen: bool,
    },
    /// A quiet row: "23:18 to 7:52", "The PC was off", "8 h 34 min".
    Gap {
        times: String,
        words: String,
        length: String,
    },
}

/// What Tasklumen said about the chosen finding.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    /// "What Tasklumen said at 14:05".
    pub(crate) heading: String,
    pub(crate) sentence: Sentence,
    /// "From 14:05 to 14:08, 3 minutes."
    pub(crate) when: String,
    /// The app of the finding: a link to it if it runs, else words that say that it does not.
    pub(crate) app: Option<AppNow>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AppNow {
    /// "Show Harbor Sync in Processes", and the app as it runs now.
    Runs(String, GroupId),
    /// "Harbor Sync is not running now."
    Gone(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    /// Instead of everything else: the history is off.
    pub(crate) off: bool,
    pub(crate) title: Sentence,
    /// The ranges, with their names and whether each is chosen and can be chosen.
    pub(crate) ranges: Vec<(String, bool, bool)>,
    /// Empty while the answer is on its way.
    pub(crate) columns: Vec<Column>,
    pub(crate) holes: Vec<Hole>,
    /// The column with the chosen finding.
    pub(crate) chosen_column: Option<usize>,
    /// The beginnings of the findings, the oldest first, and the chosen one: the arrow keys go from
    /// one to the next in time.
    pub(crate) findings: Vec<i64>,
    pub(crate) chosen: Option<i64>,
    /// The newest finding as one line, for the last hour on Now: its beginning, and "14:05 Disk
    /// busy: Harbor Sync, 3 minutes".
    pub(crate) newest: Option<(i64, String)>,
    /// Under the picture: the time at its start, and at its end.
    pub(crate) from: String,
    pub(crate) to: String,
    /// Ticks in between, at whole hours or days: the column at which each stands, from 0, and its
    /// words.
    pub(crate) ticks: Vec<(f32, String)>,
    pub(crate) rows: Vec<Row>,
    pub(crate) said: Option<Said>,
}

fn text(texts: &Texts, id: &str, args: &[(&str, Value)]) -> String {
    texts.text(id, args).unwrap_or_else(|| id.to_owned())
}

fn number(value: i64) -> Value {
    Value::Number(value as f64)
}

/// "14:05", in the time of this PC.
pub(crate) fn clock(unix_s: i64, utc_offset_s: i64) -> String {
    let second = (unix_s + utc_offset_s).rem_euclid(DAY);
    format!("{}:{:02}", second / HOUR, second / MINUTE % 60)
}

/// How long it lasted, short, for the list: "45 s", "3 min", "8 h 34 min".
fn short_length(seconds: i64, texts: &Texts) -> String {
    let seconds = seconds.max(0);
    if seconds < MINUTE {
        return text(texts, "look-seconds", &[("seconds", number(seconds))]);
    }
    let minutes = (seconds + 30) / MINUTE;
    if minutes < 60 {
        return text(texts, "look-minutes", &[("minutes", number(minutes))]);
    }
    let args = [
        ("hours", number(minutes / 60)),
        ("minutes", number(minutes % 60)),
    ];
    text(texts, "look-hours", &args)
}

/// How long it lasted, in words, in the steps of `proof.md` 4: "3 minutes".
fn long_length(seconds: i64, texts: &Texts) -> String {
    let seconds = seconds.max(0);
    let (id, count) = match seconds {
        0..120 => ("span-seconds", seconds),
        120..7200 => ("span-minutes", (seconds + 30) / MINUTE),
        _ => ("span-hours", (seconds + HOUR / 2) / HOUR),
    };
    text(texts, id, &[("count", number(count))])
}

/// The day of a time of this PC, for the list and the ends of the picture: "Today", "Yesterday",
/// "17 December".
fn day_name(unix_s: i64, now: i64, utc_offset_s: i64, texts: &Texts) -> String {
    let day = |time: i64| (time + utc_offset_s).div_euclid(DAY);
    match day(now) - day(unix_s) {
        0 => text(texts, "history-today", &[]),
        1 => text(texts, "look-yesterday", &[]),
        _ => date(unix_s, utc_offset_s, texts),
    }
}

fn date(unix_s: i64, utc_offset_s: i64, texts: &Texts) -> String {
    let (day, month) = day_and_month(unix_s, utc_offset_s);
    let args = [
        ("day", Value::Text(day.to_string())),
        ("month", number(month)),
    ];
    text(texts, "look-date", &args)
}

/// The end of a finding: stored, or the end of its run, or up to when there is data.
pub(crate) fn end_of(verdict: &StoredVerdict, answer: &LookBack) -> i64 {
    if let Some(end) = verdict.t_end {
        return end.max(verdict.t_start);
    }
    let next_gap = answer.gaps.iter().map(|gap| gap.range.start);
    let next_gap = next_gap.filter(|start| *start >= verdict.t_start).min();
    let until = answer.until.unwrap_or(verdict.t_start);
    next_gap.unwrap_or(until).max(verdict.t_start)
}

/// The short title of a finding with its app (`proof.md` 8).
pub(crate) fn short_title(verdict: &StoredVerdict, texts: &Texts) -> String {
    let what = texts
        .marked(verdict.variant.short().name(), &verdict.args)
        .plain();
    let Some((_, app)) = &verdict.app else {
        return what;
    };
    let id = if verdict.variant == VariantId::DiskBusyLikely {
        "short-with-app-likely"
    } else {
        "short-with-app"
    };
    let args = [
        ("what", Value::Text(what.clone())),
        ("app", Value::Text(app.to_string())),
    ];
    texts.text(id, &args).unwrap_or(what)
}

/// The values of the sentence, with its app again.
pub(crate) fn args_of(verdict: &StoredVerdict) -> Args {
    let app = verdict.app.as_ref().map(|(key, name)| {
        let app = Arg::App {
            group: GroupId(0),
            key: key.clone(),
            title: Title::Name(name.clone()),
        };
        (ArgName::App, app)
    });
    let stored = verdict.args.iter().map(|(name, arg)| (name, arg.clone()));
    stored.chain(app).collect()
}

/// Whether stored findings about memory, processor, disk or heat cover more than half of a bucket.
/// Then it counts as at least at the line (`proof.md` 7).
fn found(bucket: &Bucket, step_s: i64, answer: &LookBack) -> bool {
    let rules = [RuleId::R01, RuleId::R02, RuleId::R03, RuleId::R04];
    let end = bucket.t + step_s;
    let covered: i64 = answer
        .verdicts
        .iter()
        .filter(|verdict| verdict.rule.is_some_and(|rule| rules.contains(&rule)))
        .map(|verdict| {
            let from = verdict.t_start.max(bucket.t);
            let to = end_of(verdict, answer).min(end);
            (to - from).max(0)
        })
        .sum();
    covered * 2 > step_s
}

/// The words for columns without anything measured: what covers the most of them.
fn hole_words(time: TimeRange, answer: &LookBack, texts: &Texts) -> String {
    let mut best: Option<(i64, GapKind)> = None;
    for gap in &answer.gaps {
        let covered = gap.range.end.min(time.end) - gap.range.start.max(time.start);
        if covered > best.map_or(0, |(most, _)| most) {
            best = Some((covered, gap.why));
        }
    }
    let length = time.end - time.start;
    let why = best.filter(|(covered, _)| covered * 2 >= length);
    gap_words(why.map(|(_, why)| why), texts)
}

fn gap_words(why: Option<GapKind>, texts: &Texts) -> String {
    let id = match why {
        Some(GapKind::PcOff) => "look-gap-off",
        Some(GapKind::Asleep) => "look-gap-asleep",
        Some(GapKind::Paused) => "look-gap-paused",
        Some(GapKind::NotRunning) => "look-gap-not-running",
        Some(GapKind::ClockSet) | None => "look-gap-unknown",
    };
    text(texts, id, &[])
}

/// Everything the page shows. The snapshot gives the time, how much memory there is, and which apps
/// run.
pub(crate) fn page(
    asked: &Asked,
    keep: bool,
    keep_days: u32,
    utc_offset_s: i64,
    snapshot: &Snapshot,
    texts: &Texts,
) -> Shown {
    let now = snapshot.unix_s;
    let range = RANGES[asked.range.min(RANGES.len() - 1)];
    let names = [
        text(texts, "range-hour", &[]),
        text(texts, "range-day", &[]),
        text(texts, "settings-days", &[("days", number(7))]),
        text(texts, "settings-days", &[("days", number(30))]),
    ];
    let kept_s = i64::from(keep_days) * DAY;
    let ranges = RANGES.iter().zip(names).enumerate();
    let ranges = ranges.map(|(at, (one, name))| (name, at == asked.range, one.span_s <= kept_s));
    let mut shown = Shown {
        ranges: ranges.collect(),
        ..Shown::default()
    };
    if !keep {
        shown.off = true;
        shown.title = texts.marked("look-off", &Args::default());
        return shown;
    }
    // Until the answer for the time of now comes, the last one of the same length stays.
    let answer = asked
        .answer
        .as_ref()
        .filter(|(at, _)| at.end - at.start == range.span_s);
    let time = answer.map_or_else(|| range.time(now, utc_offset_s), |(at, _)| *at);
    let day = |unix_s: i64| (unix_s + utc_offset_s).div_euclid(DAY);
    let at = clock(time.start, utc_offset_s);
    shown.from = if (time.start + utc_offset_s).rem_euclid(DAY) == 0 {
        date(time.start, utc_offset_s, texts)
    } else if day(time.start) == day(now) {
        at
    } else if day(time.start) + 1 == day(now) {
        text(texts, "look-at-yesterday", &[("time", Value::Text(at))])
    } else {
        date(time.start, utc_offset_s, texts)
    };
    shown.to = text(texts, "now-now", &[]);
    let columns = range.columns();
    let at_column = |unix_s: i64| (unix_s - time.start) as f32 / range.column_s as f32;
    let mut tick = (time.start + utc_offset_s).div_euclid(range.tick_s) * range.tick_s;
    tick += range.tick_s - utc_offset_s;
    while tick < time.end {
        let words = if range.tick_s >= DAY {
            date(tick, utc_offset_s, texts)
        } else {
            clock(tick, utc_offset_s)
        };
        shown.ticks.push((at_column(tick), words));
        tick += range.tick_s;
    }

    let title = |count: usize| {
        let args = [("count", number(count as i64))];
        texts.marked_with(range.title, &Args::default(), &args)
    };
    let Some((_, answer)) = answer else {
        return shown;
    };

    // The picture.
    let limits = Thresholds::default();
    let step_s = i64::from(answer.step_s.max(1));
    let mut highest: Vec<Option<f32>> = vec![None; columns];
    for bucket in &answer.buckets {
        // A bucket with less than half of its time measured is a gap (`proof.md` 7).
        let measured = i64::from(bucket.cov_s) * 2 >= step_s;
        let place = (bucket.t - time.start).div_euclid(range.column_s);
        let Some(slot) = usize::try_from(place)
            .ok()
            .and_then(|at| highest.get_mut(at))
        else {
            continue;
        };
        let strain = measured
            .then(|| {
                let found = found(bucket, step_s, answer);
                limits.strain(bucket, snapshot, found)
            })
            .flatten();
        if let Some(strain) = strain {
            *slot = Some(slot.map_or(strain, |old| old.max(strain)));
        }
    }
    shown.columns = highest
        .iter()
        .map(|strain| Column {
            height: strain.map(|strain| strain.clamp(0., TOP) / TOP),
            above: strain.is_some_and(|strain| strain >= 1.),
            finding: None,
        })
        .collect();
    let mut first = 0;
    while first < columns {
        if highest[first].is_some() {
            first += 1;
            continue;
        }
        let count = highest[first..]
            .iter()
            .take_while(|one| one.is_none())
            .count();
        let start = time.start + first as i64 * range.column_s;
        let hole = TimeRange {
            start,
            end: (start + count as i64 * range.column_s).min(now),
        };
        if hole.start < hole.end {
            let words = hole_words(hole, answer, texts);
            shown.holes.push(Hole {
                first,
                count,
                words,
            });
        }
        first += count;
    }

    // The list, the newest first: findings, and gaps of some length between them.
    let findings: Vec<&StoredVerdict> = answer
        .verdicts
        .iter()
        .filter(|verdict| verdict.t_start >= time.start && verdict.t_start < time.end)
        .collect();
    shown.title = title(findings.len());
    for verdict in &findings {
        let place = (verdict.t_start - time.start).div_euclid(range.column_s);
        if let Some(column) = usize::try_from(place)
            .ok()
            .and_then(|at| shown.columns.get_mut(at))
        {
            column.finding = Some(
                column
                    .finding
                    .map_or(verdict.t_start, |at| at.max(verdict.t_start)),
            );
        }
    }
    shown.findings = findings.iter().map(|verdict| verdict.t_start).collect();
    shown.findings.sort_unstable();
    shown.newest = findings
        .iter()
        .max_by_key(|verdict| verdict.t_start)
        .map(|verdict| {
            let length = end_of(verdict, answer) - verdict.t_start;
            let args = [
                ("time", Value::Text(clock(verdict.t_start, utc_offset_s))),
                ("title", Value::Text(short_title(verdict, texts))),
                ("length", Value::Text(long_length(length, texts))),
            ];
            (verdict.t_start, text(texts, "now-hour-event", &args))
        });
    let chosen = asked
        .chosen
        .and_then(|at| findings.iter().find(|verdict| verdict.t_start == at))
        .or(findings.last())
        .copied();
    enum Entry<'a> {
        Finding(&'a StoredVerdict),
        Gap(TimeRange, GapKind),
    }
    let gaps = answer.gaps.iter().filter(|gap| {
        gap.range.end - gap.range.start >= LISTED_GAP_S && gap.range.start >= time.start
    });
    let mut entries: Vec<(i64, Entry<'_>)> = findings
        .iter()
        .map(|verdict| (verdict.t_start, Entry::Finding(verdict)))
        .chain(gaps.map(|gap| (gap.range.start, Entry::Gap(gap.range, gap.why))))
        .collect();
    entries.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut last_day = None;
    for (at, entry) in entries {
        let day = (at + utc_offset_s).div_euclid(DAY);
        if last_day != Some(day) {
            last_day = Some(day);
            shown
                .rows
                .push(Row::Day(day_name(at, now, utc_offset_s, texts)));
        }
        shown.rows.push(match entry {
            Entry::Finding(verdict) => Row::Finding {
                at,
                time: clock(at, utc_offset_s),
                title: short_title(verdict, texts),
                length: short_length(end_of(verdict, answer) - at, texts),
                chosen: chosen.is_some_and(|chosen| std::ptr::eq(chosen, verdict)),
            },
            Entry::Gap(gap, why) => Row::Gap {
                times: text(
                    texts,
                    "look-gap-times",
                    &[
                        ("from", Value::Text(clock(gap.start, utc_offset_s))),
                        ("to", Value::Text(clock(gap.end, utc_offset_s))),
                    ],
                ),
                words: gap_words(Some(why), texts),
                length: short_length(gap.end - gap.start, texts),
            },
        });
    }

    // What was said about the chosen one.
    if let Some(verdict) = chosen {
        shown.chosen = Some(verdict.t_start);
        let place = (verdict.t_start - time.start).div_euclid(range.column_s);
        shown.chosen_column = usize::try_from(place).ok().filter(|at| *at < columns);
        let start = clock(verdict.t_start, utc_offset_s);
        let end = end_of(verdict, answer);
        let when = [
            ("from", Value::Text(start.clone())),
            ("to", Value::Text(clock(end, utc_offset_s))),
            (
                "length",
                Value::Text(long_length(end - verdict.t_start, texts)),
            ),
        ];
        let app = verdict.app.as_ref().map(|(key, name)| {
            let groups = snapshot.apps.get();
            let runs = groups.and_then(|groups| groups.iter().find(|group| group.key == *key));
            let args = [("app", Value::Text(name.to_string()))];
            if let Some(group) = runs {
                AppNow::Runs(text(texts, "look-show-app", &args), group.id)
            } else {
                AppNow::Gone(text(texts, "look-app-gone", &args))
            }
        });
        shown.said = Some(Said {
            heading: text(texts, "look-said", &[("time", Value::Text(start))]),
            sentence: texts.sentence(verdict.variant, &args_of(verdict)),
            when: text(texts, "look-when", &when),
            app,
        });
    }
    shown
}

#[cfg(test)]
mod tests;
