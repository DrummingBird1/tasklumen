//! What the page Settings shows (`system-surfaces.md` 2.3). So far the group History; the other
//! groups join it when what they switch exists. A change works at once; there is no "Save".

use tasklumen_core::history::{Deletion, Erasing, HistoryState, KEEP_DAYS};
use tasklumen_i18n::{Texts, Value};

/// One row: its name, and one or two lines under it that explain it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryGroup {
    pub(crate) title: String,
    pub(crate) keep: Row,
    pub(crate) on: bool,
    pub(crate) keep_for: Row,
    /// The lengths, with their words, and whether each one is chosen.
    pub(crate) lengths: Vec<(u32, String, bool)>,
    pub(crate) delete: Row,
    /// The buttons of "Keep for" and of "Delete history" work.
    pub(crate) can_change: bool,
    pub(crate) can_delete: bool,
}

/// What the user clicked, which deletes something. It is asked first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    TurnOff,
    Delete(Deletion),
}

/// The question before a deletion (`system-surfaces.md` 2.3.1). "Cancel" comes first, is the main
/// button and has the focus, so that Enter never deletes by accident.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) cancel: String,
    pub(crate) go: String,
}

fn word(texts: &Texts, id: &str) -> String {
    texts.text(id, &[]).unwrap_or_else(|| id.to_owned())
}

fn days(texts: &Texts, id: &str, days: u32) -> String {
    texts
        .text(id, &[("days", Value::Number(f64::from(days)))])
        .unwrap_or_else(|| id.to_owned())
}

pub(crate) fn history(state: &HistoryState, texts: &Texts) -> HistoryGroup {
    let keep_text = match state.file_bytes {
        Some(bytes) => texts
            .text(
                "settings-keep-for-text",
                &[("size", Value::Text(texts.units().bytes(bytes)))],
            )
            .unwrap_or_default(),
        None => word(texts, "settings-keep-for-no-size"),
    };
    let deleting = match state.erasing {
        Erasing::Running => "settings-deleting",
        Erasing::Done => "settings-deleted",
        Erasing::None if !state.keep => "settings-delete-off",
        Erasing::None => "settings-delete-text",
    };
    HistoryGroup {
        title: word(texts, "settings-history"),
        keep: Row {
            name: word(texts, "settings-keep"),
            text: word(texts, "settings-keep-text"),
        },
        on: state.keep,
        keep_for: Row {
            name: word(texts, "settings-keep-for"),
            text: keep_text,
        },
        lengths: KEEP_DAYS
            .iter()
            .map(|&length| {
                let chosen = length == state.keep_days;
                (length, days(texts, "settings-days", length), chosen)
            })
            .collect(),
        delete: Row {
            name: word(texts, "settings-delete"),
            text: word(texts, deleting),
        },
        can_change: state.keep,
        can_delete: state.keep && state.erasing != Erasing::Running,
    }
}

pub(crate) fn question(ask: Ask, state: &HistoryState, texts: &Texts) -> Question {
    let length = state.keep_days;
    let (title, text, go) = match ask {
        Ask::TurnOff => (
            word(texts, "ask-turn-off"),
            days(texts, "ask-turn-off-text", length),
            word(texts, "ask-turn-off-button"),
        ),
        Ask::Delete(Deletion::All) => (
            word(texts, "ask-delete-all"),
            days(texts, "ask-delete-all-text", length),
            word(texts, "settings-delete-all"),
        ),
        Ask::Delete(Deletion::LastHour) => (
            word(texts, "ask-delete-hour"),
            word(texts, "ask-delete-part-text"),
            word(texts, "ask-delete-button"),
        ),
        Ask::Delete(Deletion::LastDay) => (
            word(texts, "ask-delete-day"),
            word(texts, "ask-delete-part-text"),
            word(texts, "ask-delete-button"),
        ),
    };
    Question {
        title,
        text,
        cancel: word(texts, "settings-cancel"),
        go,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts() -> Texts {
        Texts::english()
    }

    #[test]
    fn the_group_says_how_large_the_file_is_and_what_is_chosen() {
        let state = HistoryState {
            file_bytes: Some(15 * 1024 * 1024),
            ..HistoryState::default()
        };
        let group = history(&state, &texts());
        assert_eq!(group.title, "History");
        assert_eq!(group.keep.name, "Keep a history on this PC");
        assert!(group.on && group.can_change && group.can_delete);
        assert_eq!(
            group.keep_for.text,
            "The file is 15 MB now. It is not encrypted: programs that run under your account can read it."
        );
        let lengths: Vec<_> = group
            .lengths
            .iter()
            .map(|(length, words, chosen)| (*length, words.as_str(), *chosen))
            .collect();
        assert_eq!(
            lengths,
            [
                (1, "1 day", false),
                (7, "7 days", false),
                (30, "30 days", true)
            ]
        );
        assert_eq!(group.delete.text, "Deleted history cannot be brought back.");
    }

    #[test]
    fn without_a_history_nothing_can_be_deleted_or_shortened() {
        let state = HistoryState {
            keep: false,
            ..HistoryState::default()
        };
        let group = history(&state, &texts());
        assert!(!group.on && !group.can_change && !group.can_delete);
        assert!(!group.keep_for.text.contains("MB"));
        assert_eq!(group.delete.text, "There is no history while it is off.");
    }

    #[test]
    fn a_deletion_says_when_it_is_really_done() {
        let mut state = HistoryState {
            erasing: Erasing::Running,
            ..HistoryState::default()
        };
        let group = history(&state, &texts());
        assert!(!group.can_delete);
        assert_eq!(group.delete.text, "The deletion is still being finished.");
        state.erasing = Erasing::Done;
        let group = history(&state, &texts());
        assert!(group.can_delete);
        assert_eq!(group.delete.text, "History deleted.");
    }

    #[test]
    fn every_question_names_what_goes_and_offers_cancel() {
        let mut state = HistoryState::default();
        let texts = texts();
        let all = question(Ask::Delete(Deletion::All), &state, &texts);
        assert_eq!(all.title, "Delete all history?");
        assert_eq!(
            all.text,
            "The history of the last 30 days is removed from this PC. It cannot be brought back. Your settings stay."
        );
        assert_eq!(
            (all.cancel.as_str(), all.go.as_str()),
            ("Cancel", "Delete all")
        );
        state.keep_days = 1;
        let off = question(Ask::TurnOff, &state, &texts);
        assert_eq!(off.title, "Turn off the history?");
        assert!(
            off.text
                .starts_with("The history of the last day is removed"),
            "{}",
            off.text
        );
        assert_eq!(off.go, "Turn off");
        let hour = question(Ask::Delete(Deletion::LastHour), &state, &texts);
        assert_eq!(hour.title, "Delete the history of the last hour?");
        assert_eq!(hour.go, "Delete");
        let day = question(Ask::Delete(Deletion::LastDay), &state, &texts);
        assert_eq!(day.title, "Delete the history of the last 24 hours?");
        for question in [all, off, hour, day] {
            assert!(!question.text.contains('{'), "{question:?}");
        }
    }
}
