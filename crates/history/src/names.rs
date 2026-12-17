//! The table with the names of the apps. All others have only its numbers.

use crate::{rows::AppRow, schema::Sql};
use rusqlite::{Connection, OptionalExtension, Row};
use std::{collections::HashMap, sync::Arc};
use tasklumen_core::{
    history::AppTotal,
    model::{AppKey, AppKind},
};

/// The number of all apps together that have no row of their own.
pub(crate) const OTHERS: i64 = 0;

pub(crate) const SECONDS_OF_DAY: i64 = 86_400;

/// What is known about an app at this moment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppFacts {
    pub(crate) key: AppKey,
    pub(crate) name: Arc<str>,
    pub(crate) publisher: Option<Arc<str>>,
    /// `None`: a headline does not say it.
    pub(crate) kind: Option<AppKind>,
}

impl AppFacts {
    /// `None` for all others together.
    pub(crate) fn of_row(row: &AppRow) -> Option<Self> {
        row.app.as_ref().map(|app| Self {
            key: app.key.clone(),
            name: app.name.clone(),
            publisher: app.publisher.clone(),
            kind: Some(app.kind),
        })
    }

    pub(crate) fn of_total(total: &AppTotal) -> Option<Self> {
        (total.kind != AppKind::Others).then(|| Self {
            key: total.key.clone(),
            name: total.name.clone(),
            publisher: total.publisher.clone(),
            kind: Some(total.kind),
        })
    }

    /// Reads the columns key, name, publisher and kind. `None` if no app can be like this, so the
    /// file is damaged.
    pub(crate) fn read(row: &Row<'_>, first: usize) -> Sql<Option<Self>> {
        let key: Arc<str> = row.get(first)?;
        let kind: i64 = row.get(first + 3)?;
        let kind = u8::try_from(kind).ok().and_then(AppKind::from_number);
        let (Ok(key), Some(kind)) = (AppKey::try_from(key), kind) else {
            return Ok(None);
        };
        Ok(Some(Self {
            key,
            name: row.get(first + 1)?,
            publisher: row.get(first + 2)?,
            kind: Some(kind),
        }))
    }
}

/// The names behind the numbers of the file.
pub(crate) fn names(db: &Connection) -> Sql<HashMap<i64, AppFacts>> {
    let mut rows = db.prepare("SELECT id, key, name, publisher, kind FROM app")?;
    let mut rows = rows.query(())?;
    let mut names = HashMap::new();
    while let Some(row) = rows.next()? {
        if let Some(app) = AppFacts::read(row, 1)? {
            names.insert(row.get(0)?, app);
        }
    }
    Ok(names)
}

/// `None` if the file knows nothing about this app.
pub(crate) fn id_of(db: &Connection, key: &AppKey) -> Sql<Option<i64>> {
    let mut id = db.prepare("SELECT id FROM app WHERE key = ?1")?;
    id.query_row([key.as_str()], |row| row.get(0)).optional()
}

/// What the file says about the apps that were seen since it was opened. So the table is written
/// only when something is new.
#[derive(Debug, Default)]
pub(crate) struct AppIds(HashMap<AppKey, Seen>);

#[derive(Debug)]
struct Seen {
    id: i64,
    facts: AppFacts,
    day: i64,
}

impl AppIds {
    /// The number of an app that was seen at this time. Gives it one if it is new.
    pub(crate) fn id(&mut self, db: &Connection, facts: Option<AppFacts>, t: i64) -> Sql<i64> {
        let Some(facts) = facts else {
            return Ok(OTHERS);
        };
        let day = t.div_euclid(SECONDS_OF_DAY);
        if let Some(seen) = self.0.get(&facts.key)
            && seen.day >= day
            && (facts.kind.is_none() || seen.facts == facts)
        {
            return Ok(seen.id);
        }
        let mut app = db.prepare(
            "INSERT INTO app (key, name, publisher, kind, last_seen)
             VALUES (?1, ?2, ?3, coalesce(?4, 0), ?5)
             ON CONFLICT (key) DO UPDATE SET
               name = excluded.name,
               publisher = coalesce(excluded.publisher, publisher),
               kind = coalesce(?4, kind),
               last_seen = max(last_seen, excluded.last_seen)
             RETURNING id",
        )?;
        let kind = facts.kind.map(|kind| kind as i64);
        let values = (facts.key.as_str(), &facts.name, &facts.publisher, kind, day);
        let id = app.query_row(values, |row| row.get(0))?;
        self.0.insert(facts.key.clone(), Seen { id, facts, day });
        Ok(id)
    }

    /// After the file lost something: rows were deleted, or a transaction failed.
    pub(crate) fn forget(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{STEPS, open_to_write};

    fn facts(name: &str, kind: Option<AppKind>) -> AppFacts {
        AppFacts {
            key: AppKey::of_program(None, "x.exe"),
            name: name.into(),
            publisher: kind.map(|_| "Maker".into()),
            kind,
        }
    }

    #[test]
    fn an_app_keeps_its_number_and_gets_its_newest_name() {
        let folder = tempfile::tempdir().unwrap();
        let db = open_to_write(&folder.path().join("history.db"), false, STEPS).unwrap();
        let mut ids = AppIds::default();
        assert_eq!(ids.id(&db, None, 0).unwrap(), OTHERS);
        // A headline can be the first that mentions an app. It knows less about it.
        let id = ids.id(&db, Some(facts("Old", None)), 0).unwrap();
        for (name, kind, day) in [
            ("Old", Some(AppKind::Service), 3),
            ("New", Some(AppKind::Service), 3),
            ("New", None, 2),
            ("New", Some(AppKind::Service), 5),
        ] {
            let t = day * SECONDS_OF_DAY + 7;
            assert_eq!(ids.id(&db, Some(facts(name, kind)), t).unwrap(), id);
        }
        assert_eq!(
            names(&db).unwrap()[&id],
            facts("New", Some(AppKind::Service))
        );
        let seen = "SELECT last_seen FROM app WHERE key = 'exe:?/x.exe'";
        let seen = || db.query_row(seen, (), |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(seen(), 5);
        ids.forget();
        let again = facts("New", Some(AppKind::Service));
        assert_eq!(ids.id(&db, Some(again.clone()), 0).unwrap(), id);
        assert_eq!(id_of(&db, &again.key).unwrap(), Some(id));
        assert_eq!(
            id_of(&db, &AppKey::of_program(None, "y.exe")).unwrap(),
            None
        );
        assert_eq!(names(&db).unwrap()[&OTHERS].kind, Some(AppKind::Others));
    }
}
