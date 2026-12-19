//! What the page Services shows (`system-pages.md` 2.5): every service of Windows, sorted by name,
//! with what it does, its state, how it starts and its process.

use std::sync::Arc;
use tasklumen_core::model::{ServiceRow, ServiceStart, ServiceState, Sig, Snapshot, Why};
use tasklumen_i18n::{Texts, Value};

use crate::now::MISSING;

/// One value of a row, or a dash with the reason it is missing (`system-pages.md` 1.6).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) text: String,
    /// For the tooltip of a dash.
    pub(crate) why: Option<String>,
}

impl Cell {
    fn value(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            why: None,
        }
    }

    fn missing(why: String) -> Self {
        Self {
            text: MISSING.to_owned(),
            why: Some(why),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// The name that Windows uses, which does not change with the language.
    pub(crate) key: Arc<str>,
    pub(crate) name: String,
    pub(crate) what: Cell,
    /// "Running", "Stopped", "Starting…".
    pub(crate) state: String,
    /// The mark is filled while it runs, a frame when it is stopped (`system-pages.md` 1.5).
    pub(crate) running: bool,
    pub(crate) starts: Cell,
    pub(crate) pid: Cell,
    pub(crate) selected: bool,
}

/// The page, in one of its states (`system-pages.md` 1.6).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum List {
    /// The title says what is read; nothing else stands yet.
    Reading(String),
    /// An empty list is always a failure: the title and a sentence that nothing was changed.
    Failed { title: String, text: String },
    Rows {
        title: String,
        /// "214 services", under the head of the names.
        count: String,
        rows: Vec<Row>,
    },
}

fn text(texts: &Texts, id: &str) -> String {
    texts.text(id, &[]).unwrap_or_else(|| id.to_owned())
}

fn state(texts: &Texts, state: ServiceState) -> String {
    text(
        texts,
        match state {
            ServiceState::Running => "service-running",
            ServiceState::Stopped => "service-stopped",
            ServiceState::StartPending => "service-starting",
            ServiceState::StopPending => "service-stopping",
            ServiceState::Paused => "service-paused",
            ServiceState::PausePending => "service-pausing",
            ServiceState::ContinuePending => "service-resuming",
        },
    )
}

/// The title follows the selection: "Print Spooler is running."
fn said(texts: &Texts, row: &ServiceRow) -> String {
    let id = match row.state {
        ServiceState::Running => "services-is-running",
        ServiceState::Stopped => "services-is-stopped",
        ServiceState::StartPending => "services-is-starting",
        ServiceState::StopPending => "services-is-stopping",
        ServiceState::Paused | ServiceState::PausePending | ServiceState::ContinuePending => {
            "services-is-paused"
        }
    };
    let name = Value::Text(row.display_name.to_string());
    texts.text(id, &[("name", name)]).unwrap_or_default()
}

fn starts(texts: &Texts, start: &Sig<ServiceStart>) -> Cell {
    match start {
        Sig::Value(start) => Cell::value(text(
            texts,
            match start {
                ServiceStart::Automatic => "service-start-automatic",
                ServiceStart::AutomaticDelayed => "service-start-delayed",
                ServiceStart::Manual => "service-start-manual",
                ServiceStart::Disabled => "service-start-disabled",
            },
        )),
        Sig::Unavailable(why) => Cell::missing(crate::performance::why(texts, *why)),
    }
}

fn what(texts: &Texts, description: &Sig<Arc<str>>) -> Cell {
    match description {
        Sig::Value(words) if !words.trim().is_empty() => Cell::value(words.trim()),
        Sig::Value(_) => Cell::missing(text(texts, "services-no-description")),
        Sig::Unavailable(why) => Cell::missing(crate::performance::why(texts, *why)),
    }
}

/// The list, sorted by name as people read it. `selected` is the name Windows uses.
pub(crate) fn list(snapshot: Option<&Snapshot>, selected: Option<&str>, texts: &Texts) -> List {
    let reading = || List::Reading(text(texts, "services-reading"));
    let Some(snapshot) = snapshot else {
        return reading();
    };
    let services = match snapshot.services.data.value() {
        Some(services) => services,
        None => {
            return match snapshot.services.data.why() {
                Some(Why::NotSampledYet) | None => reading(),
                Some(why) => List::Failed {
                    title: text(texts, "services-failed"),
                    text: format!(
                        "{} {}",
                        crate::performance::why(texts, why),
                        text(texts, "services-unchanged")
                    ),
                },
            };
        }
    };
    if services.is_empty() {
        return List::Failed {
            title: text(texts, "services-failed"),
            text: text(texts, "services-unchanged"),
        };
    }
    let mut sorted: Vec<&ServiceRow> = services.iter().collect();
    sorted.sort_by_cached_key(|row| (row.display_name.to_lowercase(), row.name.clone()));
    let chosen = selected.and_then(|key| sorted.iter().find(|row| &*row.name == key));
    let title = match chosen {
        Some(row) => said(texts, row),
        None => {
            let running = sorted
                .iter()
                .filter(|row| row.state == ServiceState::Running)
                .count();
            texts
                .text(
                    "services-title",
                    &[
                        ("running", Value::Number(running as f64)),
                        ("count", Value::Number(sorted.len() as f64)),
                    ],
                )
                .unwrap_or_default()
        }
    };
    let count = texts
        .text(
            "services-count",
            &[("count", Value::Number(sorted.len() as f64))],
        )
        .unwrap_or_default();
    let rows = sorted
        .into_iter()
        .map(|row| Row {
            key: row.name.clone(),
            name: row.display_name.to_string(),
            what: what(texts, &row.description),
            state: state(texts, row.state),
            running: matches!(
                row.state,
                ServiceState::Running | ServiceState::StopPending | ServiceState::PausePending
            ),
            starts: starts(texts, &row.start),
            pid: match row.proc {
                Some(proc) => Cell::value(proc.pid.to_string()),
                None => Cell::missing(text(texts, "services-no-pid")),
            },
            selected: selected == Some(&*row.name),
        })
        .collect();
    List::Rows { title, count, rows }
}

/// The columns, from the start, that fit in this width. What leaves first when the window gets
/// narrow: how it starts, then the PID, then what it does (`system-pages.md` 2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Columns {
    pub(crate) what: bool,
    pub(crate) starts: bool,
    pub(crate) pid: bool,
}

pub(crate) const NAME: f32 = 250.;
pub(crate) const WHAT: f32 = 300.;
pub(crate) const STATE: f32 = 94.;
pub(crate) const STARTS: f32 = 143.;
pub(crate) const PID: f32 = 60.;

impl Columns {
    pub(crate) fn fit(width: f32) -> Self {
        let mut columns = Self {
            what: true,
            starts: true,
            pid: true,
        };
        let need = |columns: &Self| {
            NAME + STATE
                + if columns.what { WHAT } else { 0. }
                + if columns.starts { STARTS } else { 0. }
                + if columns.pid { PID } else { 0. }
        };
        for leave in [
            |columns: &mut Self| columns.starts = false,
            |columns: &mut Self| columns.pid = false,
            |columns: &mut Self| columns.what = false,
        ] {
            if need(&columns) <= width {
                break;
            }
            leave(&mut columns);
        }
        columns
    }
}

#[cfg(test)]
mod tests;
