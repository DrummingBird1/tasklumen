//! What the page Startup apps shows (`system-pages.md` 2.2): the apps that start with Windows, then
//! those that do not. The list is asked for when the page opens, so a row moves to the other group
//! only when the page is opened again.

use std::sync::Arc;
use tasklumen_core::model::{
    Answer, Found, Impact, Refused, RequestId, Sig, StartupItem, StartupSource,
};
use tasklumen_i18n::{Texts, Value};

use crate::details::Cell;

/// The question for the list, and what came back.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Asked {
    /// Still open: more can come.
    pub(crate) id: Option<RequestId>,
    pub(crate) items: Option<Result<Vec<StartupItem>, Refused>>,
    /// The selected row, by [`key`].
    pub(crate) selected: Option<Arc<str>>,
}

impl Asked {
    /// Keeps what an answer holds. Every answer has all that is known so far.
    pub(crate) fn take(&mut self, answer: Answer) {
        if answer.done {
            self.id = None;
        }
        self.items = Some(answer.result.map(|found| match found {
            Found::Startup(items) => items,
            _ => Vec::new(),
        }));
    }
}

/// Two entries can have the same name, never the same command from the same place.
pub(crate) fn key(item: &StartupItem) -> Arc<str> {
    format!("{:?}\u{1f}{}", item.source, item.command).into()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) key: Arc<str>,
    pub(crate) name: String,
    /// What an entry is that is no file of the Startup folder or the registry.
    pub(crate) kind: Option<String>,
    pub(crate) impact: Cell,
    pub(crate) publisher: Cell,
    /// `None`: Windows did not say.
    pub(crate) on: Option<bool>,
    /// Only an administrator can switch it.
    pub(crate) shield: bool,
    pub(crate) selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) title: String,
    pub(crate) rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Page {
    /// Asked, nothing came yet.
    Reading(String),
    Failed(String),
    /// No app starts by itself, and none is switched off.
    Nothing(String),
    Table {
        title: String,
        /// "9 entries".
        count: String,
        groups: Vec<Group>,
    },
}

fn text(texts: &Texts, id: &str) -> String {
    texts.text(id, &[]).unwrap_or_else(|| id.to_owned())
}

fn missing(texts: &Texts, head: &str, why: tasklumen_core::model::Why) -> Cell {
    Cell::missing(format!(
        "{} {}",
        text(texts, head),
        crate::performance::why(texts, why)
    ))
}

/// The highest first; one that was not measured last.
fn weight(item: &StartupItem) -> u8 {
    match item.impact {
        Sig::Value(Impact::High) => 0,
        Sig::Value(Impact::Medium) => 1,
        Sig::Value(Impact::Low) => 2,
        Sig::Unavailable(_) => 3,
    }
}

fn row(item: &StartupItem, selected: Option<&str>, texts: &Texts) -> Row {
    let key = key(item);
    Row {
        selected: selected == Some(&*key),
        key,
        name: item.name.to_string(),
        kind: match item.source {
            StartupSource::ScheduledTask => Some(text(texts, "startup-task")),
            StartupSource::Package => Some(text(texts, "startup-package")),
            _ => None,
        },
        impact: match item.impact {
            Sig::Value(impact) => Cell::value(
                text(
                    texts,
                    match impact {
                        Impact::High => "startup-high",
                        Impact::Medium => "startup-medium",
                        Impact::Low => "startup-low",
                    },
                ),
                false,
            ),
            Sig::Unavailable(why) => missing(texts, "startup-no-impact", why),
        },
        publisher: match &item.publisher {
            Sig::Value(publisher) => Cell::value(publisher.to_string(), false),
            Sig::Unavailable(why) => missing(texts, "startup-no-publisher", *why),
        },
        on: item.enabled.value().copied(),
        shield: item.needs_admin,
    }
}

pub(crate) fn page(asked: &Asked, texts: &Texts) -> Page {
    let items = match &asked.items {
        None => return Page::Reading(text(texts, "startup-reading")),
        Some(Err(_)) => return Page::Failed(text(texts, "startup-failed")),
        Some(Ok(items)) => items,
    };
    if items.is_empty() {
        return Page::Nothing(text(texts, "startup-nothing"));
    }
    let mut sorted: Vec<&StartupItem> = items.iter().collect();
    sorted.sort_by_cached_key(|item| (weight(item), item.name.to_lowercase()));
    let selected = asked.selected.as_deref();
    let (on, off): (Vec<&StartupItem>, Vec<&StartupItem>) = sorted
        .into_iter()
        .partition(|item| item.enabled.value() != Some(&false));
    let starting = on.len();
    let groups = [("startup-on", on), ("startup-off", off)]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(title, items)| Group {
            title: text(texts, title),
            rows: items
                .into_iter()
                .map(|item| row(item, selected, texts))
                .collect(),
        })
        .collect();
    let title = texts
        .text(
            "startup-title",
            &[("count", Value::Number(starting as f64))],
        )
        .unwrap_or_default();
    let count = texts
        .text(
            "startup-count",
            &[("count", Value::Number(items.len() as f64))],
        )
        .unwrap_or_default();
    Page::Table {
        title,
        count,
        groups,
    }
}

/// The rows in the order on the screen.
pub(crate) fn keys(asked: &Asked, texts: &Texts) -> Vec<Arc<str>> {
    match page(asked, texts) {
        Page::Table { groups, .. } => groups
            .into_iter()
            .flat_map(|group| group.rows.into_iter().map(|row| row.key))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
