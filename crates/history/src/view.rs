//! Answers from the file, together with what the running app has only in memory.

use crate::{
    links::Links,
    records::{self, Session},
    rows::{self, Apps, Part, TABLES},
    schema::Sql,
};
use rusqlite::Connection;
use std::collections::BTreeMap;
use tasklumen_core::{
    history::{
        AppTotal, AppUse, Bucket, Downsampler, HistoryRead, MemStore, Metric, Resource, Series,
        StoredVerdict, TIERS, TimeRange,
    },
    model::AppKey,
};

/// The file must not change while one question is answered.
pub(crate) struct View<'a> {
    /// `None`: there is only what is in memory.
    pub(crate) db: Option<&'a Connection>,
    /// Only for the running app.
    pub(crate) recent: Option<(&'a MemStore, &'a Links)>,
}

/// A time in which nothing was recorded, and why: "pc-off", "asleep", "not-running", "paused" or
/// "clock-set".
pub type Gap = (TimeRange, &'static str);

/// Both stores answer in the same way. Each of them has a method `ask`, which gives a [`View`] to a
/// question.
macro_rules! answer_with_views {
    ($store:ty) => {
        impl HistoryRead for $store {
            fn series(&self, metric: Metric, range: TimeRange, max_points: u32) -> Series {
                self.ask(|view| view.series(metric, range, max_points))
            }

            fn app_series(
                &self,
                app: &AppKey,
                by: Resource,
                range: TimeRange,
                max_points: u32,
            ) -> Series {
                self.ask(|view| view.app_series(app, by, range, max_points))
            }

            fn top_apps(&self, range: TimeRange, by: Resource, n: u8) -> Vec<AppUse> {
                self.ask(|view| view.top_apps(range, by, n))
            }

            fn app_totals(&self, range: TimeRange) -> Vec<AppTotal> {
                self.ask(|view| view.app_totals(range))
            }

            fn verdicts(&self, range: TimeRange) -> Vec<StoredVerdict> {
                self.ask(|view| view.verdicts(range))
            }

            fn buckets(&self, step_s: u32, range: TimeRange) -> Vec<Bucket> {
                self.ask(|view| view.buckets(step_s, range))
            }

            fn runs(&self, range: TimeRange) -> Vec<TimeRange> {
                self.ask(|view| view.runs(range))
            }

            fn recorded_until(&self) -> Option<i64> {
                self.ask(|view| view.recorded_until())
            }
        }

        impl $store {
            /// Why there is nothing in a part of this time.
            pub fn gaps(&self, range: TimeRange) -> Vec<Gap> {
                self.ask(|view| view.gaps(range))
            }

            /// When the oldest data begins, in seconds since 1970, UTC. That can be later than the
            /// user allows, because the file has a limit.
            pub fn recorded_since(&self) -> Option<i64> {
                self.ask(|view| view.recorded_since())
            }
        }
    };
}
pub(crate) use answer_with_views;

impl View<'_> {
    pub(crate) fn series(&self, metric: Metric, range: TimeRange, max_points: u32) -> Sql<Series> {
        let grid = Part::grid(range, self.now(range)?, max_points);
        let tiers = self.tiers(grid.range, |_| Apps::None)?;
        Ok(Part::series(&tiers, metric, grid))
    }

    pub(crate) fn app_series(
        &self,
        app: &AppKey,
        by: Resource,
        range: TimeRange,
        max_points: u32,
    ) -> Sql<Series> {
        let grid = Part::grid(range, self.now(range)?, max_points);
        let tiers = self.tiers(grid.range, |all_from| Apps::One(app, all_from))?;
        Ok(Part::app_series(&tiers, app, by, grid))
    }

    pub(crate) fn top_apps(&self, range: TimeRange, by: Resource, n: u8) -> Sql<Vec<AppUse>> {
        let tiers = self.tiers(range, |_| Apps::All)?;
        Ok(Part::top_apps(&tiers, range, by, n))
    }

    pub(crate) fn app_totals(&self, range: TimeRange) -> Sql<Vec<AppTotal>> {
        let mut totals = self.read(|db| records::days(db, range))?;
        if let Some((memory, _)) = self.recent {
            totals.extend(memory.days(range));
        }
        Ok(Part::add_up(totals))
    }

    pub(crate) fn buckets(&self, step_s: u32, range: TimeRange) -> Sql<Vec<Bucket>> {
        let buckets = self.parts(step_s, range, |_| Apps::None)?;
        Ok(Part::whole_inside(&buckets, range))
    }

    pub(crate) fn verdicts(&self, range: TimeRange) -> Sql<Vec<StoredVerdict>> {
        let verdicts = self.numbered_verdicts(range)?;
        Ok(verdicts.into_iter().map(|(_, verdict)| verdict).collect())
    }

    /// The headlines with a part in this time, the oldest first, with their ids in the file.
    pub(crate) fn numbered_verdicts(
        &self,
        range: TimeRange,
    ) -> Sql<Vec<(Option<i64>, StoredVerdict)>> {
        let verdicts = self.read(|db| records::verdicts(db, range))?.into_iter();
        let mut verdicts: Vec<_> = verdicts.map(|(id, one)| (Some(id), one)).collect();
        if let Some((memory, links)) = self.recent {
            for (number, newer) in memory.numbered_verdicts() {
                let id = links.verdicts.known(number);
                let older = verdicts
                    .iter_mut()
                    .find(|(old, _)| old.is_some() && *old == id);
                match older {
                    Some((_, older)) => *older = newer,
                    None => verdicts.push((id, newer)),
                }
            }
        }
        let stretches = stretches(&self.sessions()?, Downsampler::stretch);
        verdicts.retain(|(_, verdict)| Downsampler::touches(verdict, range, &stretches));
        verdicts.sort_by_key(|(_, verdict)| verdict.t_start);
        Ok(verdicts)
    }

    pub(crate) fn runs(&self, range: TimeRange) -> Sql<Vec<TimeRange>> {
        let stretches = stretches(&self.sessions()?, Downsampler::stretch);
        Ok(Downsampler::runs(&stretches, range))
    }

    pub(crate) fn gaps(&self, range: TimeRange) -> Sql<Vec<Gap>> {
        let stretches = stretches(&self.sessions()?, Downsampler::stretch);
        let gaps = Downsampler::gaps(&stretches, range).into_iter();
        Ok(gaps.map(|gap| (gap.range, gap.why.name())).collect())
    }

    pub(crate) fn recorded_until(&self) -> Sql<Option<i64>> {
        match self.recent.and_then(|(memory, _)| memory.recorded_until()) {
            Some(newest) => Ok(Some(newest)),
            None => self.read(records::recorded_until),
        }
    }

    pub(crate) fn recorded_since(&self) -> Sql<Option<i64>> {
        let mut oldest: Option<i64> = None;
        for tables in TABLES {
            let first = format!("SELECT min(t) FROM {}", tables.pc);
            let first = self.read(|db| db.query_row(&first, (), |row| row.get(0)))?;
            oldest = [oldest, first].into_iter().flatten().min();
        }
        if let Some((memory, _)) = self.recent {
            let always = TimeRange {
                start: i64::MIN,
                end: i64::MAX,
            };
            let parts = TIERS.iter().filter_map(|tier| {
                let parts = memory.parts(tier.step_s, always);
                parts.first().map(|part| part.t)
            });
            oldest = parts.chain(oldest).min();
        }
        Ok(oldest)
    }

    fn read<T: Default>(&self, rows: impl FnOnce(&Connection) -> Sql<T>) -> Sql<T> {
        self.db.map_or_else(|| Ok(T::default()), rows)
    }

    /// The time by which the tiers are chosen.
    fn now(&self, range: TimeRange) -> Sql<i64> {
        Ok(self.recorded_until()?.unwrap_or(range.end))
    }

    /// Everything that a question about this time needs. `apps` gets the beginning of the oldest
    /// bucket that is also in memory.
    fn tiers<'q>(&self, range: TimeRange, apps: impl Fn(i64) -> Apps<'q>) -> Sql<Vec<Vec<Part>>> {
        let tiers = Part::tiers(range, self.now(range)?).iter();
        tiers
            .map(|tier| self.parts(tier.step_s, range, &apps))
            .collect()
    }

    fn parts<'q>(
        &self,
        step_s: u32,
        range: TimeRange,
        apps: impl Fn(i64) -> Apps<'q>,
    ) -> Sql<Vec<Part>> {
        let file = |all_from| -> Sql<BTreeMap<i64, Part>> {
            self.read(|db| rows::parts(db, step_s, range, apps(all_from)))
        };
        let Some((memory, links)) = self.recent else {
            return Ok(file(i64::MAX)?.into_values().collect());
        };
        let recent = memory.parts(step_s, range);
        let mut parts = file(recent.first().map_or(i64::MAX, |part| part.t))?;
        for part in recent {
            // A second is either in memory or from before the start. The other tiers have buckets
            // that began before the start and go on after it.
            let base = match links.base(step_s, part.t) {
                Some(base) => base.as_ref(),
                None if step_s == TIERS[0].step_s => None,
                None => parts.get(&part.t),
            };
            let whole = base.map(|base| base.merge(&part)).unwrap_or(part);
            parts.insert(whole.t, whole);
        }
        Ok(parts.into_values().collect())
    }

    fn sessions(&self) -> Sql<Vec<Session>> {
        let mut sessions = self.read(records::sessions)?;
        let mut newer = Vec::new();
        if let Some((memory, links)) = self.recent {
            newer = Session::recorded(memory);
            let known = newer.iter();
            let known: Vec<_> = known
                .filter_map(|(number, _)| links.sessions.known(*number))
                .collect();
            sessions.retain(|(id, _)| !known.contains(id));
        }
        let sessions = sessions.into_iter().map(|(_, session)| session);
        Ok(sessions
            .chain(newer.into_iter().map(|(_, session)| session))
            .collect())
    }
}

/// The form in which the core wants them. Its type has no name here.
fn stretches<S>(
    sessions: &[Session],
    make: impl Fn(TimeRange, i64, Option<i64>, bool) -> S,
) -> Vec<S> {
    let sessions = sessions.iter();
    sessions
        .map(|one| make(one.time, one.began, one.os_start, one.quit))
        .collect()
}
