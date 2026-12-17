//! Reads the file while the app writes it, or when no app runs.

use crate::{
    StoreError,
    schema::{self, STEPS, Sql},
    view::{Gap, View, answer_with_views},
};
use rusqlite::Connection;
use std::{fmt, path::Path};
use tasklumen_core::{
    history::{
        AppTotal, AppUse, Bucket, HistoryRead, Metric, Resource, Series, StoredVerdict, TimeRange,
    },
    model::AppKey,
};

/// For one question. Drop it as soon as the answer is there.
pub struct SqliteReader {
    db: Connection,
}

impl SqliteReader {
    /// It never changes the file, and never makes a new one.
    pub fn open(file: &Path) -> Result<Self, StoreError> {
        let db = schema::open_to_read(file, STEPS)?;
        Ok(Self { db })
    }

    fn ask<T: Default>(&self, question: impl Fn(&View<'_>) -> Sql<T>) -> T {
        let answer = || {
            // Everything in it sees the file as it was at the first look.
            let db = self.db.unchecked_transaction()?;
            question(&View {
                db: Some(&db),
                recent: None,
            })
        };
        answer().unwrap_or_else(|error| {
            log::warn!("no answer: {}", schema::reason(&error));
            T::default()
        })
    }
}

answer_with_views!(SqliteReader);

/// Without the path, because that contains the name of the user.
impl fmt::Debug for SqliteReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteReader").finish_non_exhaustive()
    }
}
