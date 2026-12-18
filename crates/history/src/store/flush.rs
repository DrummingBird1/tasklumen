//! Writes what is only in memory.

use super::writer::Writer;
use crate::{
    block::MINUTE,
    names::{AppFacts, AppIds},
    platform,
    records::{self, Session},
    rows::{self, Part, TABLES, Tier},
    schema::{self, Sql},
};
use rusqlite::{Transaction, TransactionBehavior};
use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::Entry},
};

impl Writer {
    /// Writes everything that the file does not have yet. If that fails, it stays in memory.
    pub(super) fn flush(&mut self) {
        if self.file.is_none() || self.shared.second() < self.limits.earliest {
            return;
        }
        if !self.has_room() {
            self.wait_for_room();
            return;
        }
        match self.write() {
            Ok(()) => self.all_is_well(),
            Err(error) => {
                self.shared.memory.not_saved();
                self.trouble(&error);
            }
        }
    }

    fn has_room(&self) -> bool {
        let folder = self.wanted.as_ref().and_then(|wanted| wanted.path.parent());
        let free = folder.and_then(platform::free_bytes);
        free.is_none_or(|free| free >= self.limits.least_free)
    }

    fn write(&mut self) -> Sql<()> {
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        let (memory, gate) = (&self.shared.memory, &self.shared.gate);
        let unsaved = memory.unsaved();
        let sessions = Session::recorded(memory);
        let (seconds, buckets): (Vec<&Part>, Vec<&Part>) =
            unsaved.parts.iter().partition(|part| part.step_s == 1);

        // What the file had of each bucket before this program began with it.
        let mut bases = HashMap::new();
        let (verdict_ids, session_ids): (Vec<i64>, Vec<i64>) = {
            let links = &mut gate.lock().links;
            for part in &buckets {
                if let Some(base) = links.base(part.step_s, part.t) {
                    bases.insert((part.step_s, part.t), base.clone());
                }
            }
            let verdicts = unsaved.verdicts.iter();
            let verdicts = verdicts.map(|(number, _)| links.verdicts.id(*number));
            let verdicts = verdicts.collect();
            let sessions = sessions.iter();
            let sessions = sessions.map(|(number, _)| links.sessions.id(*number));
            (verdicts, sessions.collect())
        };

        // If this fails, the numbers of new apps are not in the file either.
        let mut ids = std::mem::take(&mut file.ids);
        let change = Transaction::new_unchecked(&file.db, TransactionBehavior::Immediate)?;
        write_buckets(&change, &buckets, &mut bases, &mut ids)?;
        for minute in seconds.chunk_by(|one, next| minute_of(one) == minute_of(next)) {
            let begin = minute.first().map_or(0, |part| minute_of(part));
            rows::write_seconds(&change, begin, minute)?;
        }
        for (start, total) in &unsaved.days {
            let app_id = ids.id(&change, AppFacts::of_total(total), *start)?;
            records::add_day(&change, *start, app_id, total)?;
        }
        for (id, (_, verdict)) in verdict_ids.into_iter().zip(&unsaved.verdicts) {
            let app = verdict.app.as_ref().map(|(key, name)| AppFacts {
                key: key.clone(),
                name: name.clone(),
                publisher: None,
                kind: None,
            });
            let seen = verdict.t_end.unwrap_or(verdict.t_start);
            let app_id = match app {
                Some(app) => Some(ids.id(&change, Some(app), seen)?),
                None => None,
            };
            records::write_verdict(&change, id, app_id, verdict)?;
        }
        for (id, (_, session)) in session_ids.into_iter().zip(&sessions) {
            session.write(&change, id, &self.shared.pc)?;
        }

        // Whoever asks sees each row either in memory or in the file, and never in both.
        let mut gate = gate.lock();
        change.commit()?;
        let here = memory.saved(&unsaved);
        gate.links.update(bases, |place| here.contains(place));
        drop(gate);
        file.ids = ids;
        schema::shorten_log(&file.db)
    }
}

fn minute_of(part: &Part) -> i64 {
    part.t.div_euclid(MINUTE) * MINUTE
}

/// Adds each part to its base. `bases` has those that are known, and gets the others.
fn write_buckets(
    change: &Transaction<'_>,
    parts: &[&Part],
    bases: &mut HashMap<(u32, i64), Option<Part>>,
    ids: &mut AppIds,
) -> Sql<()> {
    let blank = rows::blank_rows(change)?;
    for tables in &TABLES {
        let mut tier = Tier::new(change, tables)?;
        for part in parts.iter().filter(|part| part.step_s == tables.step_s) {
            let base = match bases.entry((part.step_s, part.t)) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => new.insert(tier.read(part.t, &blank)?),
            };
            let whole = match base {
                Some(base) => Cow::Owned(base.merge(part)),
                None => Cow::Borrowed(*part),
            };
            tier.write(&whole, |app| ids.id(change, app, part.t))?;
        }
    }
    Ok(())
}
