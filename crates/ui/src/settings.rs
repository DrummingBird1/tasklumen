//! What the page Settings shows (`system-surfaces.md` 2.3). So far the group History; the other
//! groups join it when what they switch exists. A change works at once; there is no "Save".

use tasklumen_core::{
    history::{AppTotal, Deletion, Erasing, HistoryState, KEEP_DAYS, NotRecorded},
    model::AppKind,
};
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
    /// "Pause the history", or until when it is paused.
    pub(crate) pause: Row,
    /// Paused: the row offers "Go on" instead of the two lengths of a pause.
    pub(crate) paused: bool,
    pub(crate) can_pause: bool,
    /// "Apps that are not recorded", and what it means for them.
    pub(crate) not_recorded: Row,
    /// Those apps, by name, each with "Record again".
    pub(crate) left_out: Vec<NotRecorded>,
    /// "Add an app" works.
    pub(crate) can_add: bool,
    /// "Save a copy", or how the last copy went.
    pub(crate) copy: Row,
    pub(crate) can_copy: bool,
    pub(crate) delete: Row,
    /// The buttons of "Keep for" and of "Delete history" work.
    pub(crate) can_change: bool,
    pub(crate) can_delete: bool,
}

/// What the user clicked, which deletes something. It is asked first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    TurnOff,
    Delete(Deletion),
    /// Stop recording this app; what it used goes into the sum of all others.
    LeaveOut(NotRecorded),
}

/// How the last "Save a copy" went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Copying {
    #[default]
    Idle,
    /// The dialog of Windows is open.
    Choosing,
    Saving,
    /// The name of the file, and whether it is a table.
    Saved(String, bool),
    /// The history has nothing yet.
    Empty,
    /// What Windows said.
    Failed(String),
}

/// What the row "Pause the history" offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pause {
    Hour,
    Tomorrow,
    GoOn,
}

/// What the row "Apps that are not recorded" shows under itself after "Add an app".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Picking {
    #[default]
    Closed,
    /// The apps of the history are read on another thread.
    Reading,
    /// The apps that can be chosen, by name.
    Open(Vec<NotRecorded>),
}

/// The apps of the history that can still be left out, by name, each once. The sum of all others
/// is no app.
pub(crate) fn choices(apps: &[AppTotal], not_recorded: &[NotRecorded]) -> Vec<NotRecorded> {
    let mut choices: Vec<NotRecorded> = apps
        .iter()
        .filter(|app| app.kind != AppKind::Others)
        .filter(|app| not_recorded.iter().all(|left| left.key != app.key))
        .map(|app| NotRecorded {
            key: app.key.clone(),
            name: app.name.to_string(),
        })
        .collect();
    choices.sort_by(|a, b| {
        let name = |app: &NotRecorded| app.name.to_lowercase();
        name(a).cmp(&name(b)).then_with(|| a.key.cmp(&b.key))
    });
    choices.dedup_by(|a, b| a.key == b.key);
    choices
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

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;

/// The end of a pause of one hour that begins now.
pub(crate) fn an_hour_from(now: i64) -> i64 {
    now + HOUR
}

/// The end of a pause "until tomorrow": when tomorrow begins, at midnight where the user is.
pub(crate) fn tomorrow_from(now: i64, utc_offset_s: i64) -> i64 {
    ((now + utc_offset_s).div_euclid(DAY) + 1) * DAY - utc_offset_s
}

/// `now`: `None` before the first reading, when nothing can be paused yet.
pub(crate) fn history(
    state: &HistoryState,
    now: Option<i64>,
    utc_offset_s: i64,
    copying: &Copying,
    texts: &Texts,
) -> HistoryGroup {
    let copy = match copying {
        Copying::Idle | Copying::Choosing => word(texts, "settings-copy-text"),
        Copying::Saving => word(texts, "settings-copy-saving"),
        Copying::Saved(file, table) => {
            let id = if *table {
                "settings-copy-saved-table"
            } else {
                "settings-copy-saved"
            };
            let args = [("file", Value::Text(file.clone()))];
            texts.text(id, &args).unwrap_or_default()
        }
        Copying::Empty => word(texts, "settings-copy-empty"),
        Copying::Failed(why) => texts
            .text("settings-copy-failed", &[("why", Value::Text(why.clone()))])
            .unwrap_or_default(),
    };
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
    let until = state
        .paused_until
        .zip(now)
        .filter(|&(until, now)| state.keep && until > now);
    let pause = match until {
        Some((until, now)) if until == tomorrow_from(now, utc_offset_s) => {
            word(texts, "settings-paused-tomorrow")
        }
        Some((until, _)) => texts
            .text(
                "settings-paused",
                &[(
                    "time",
                    Value::Text(crate::look_back::clock(until, utc_offset_s)),
                )],
            )
            .unwrap_or_default(),
        None => word(texts, "settings-pause"),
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
        pause: Row {
            name: pause,
            text: word(texts, "settings-pause-text"),
        },
        paused: until.is_some(),
        can_pause: state.keep && now.is_some(),
        not_recorded: Row {
            name: word(texts, "settings-not-recorded"),
            text: word(
                texts,
                if state.not_recorded.is_empty() {
                    "settings-not-recorded-none"
                } else {
                    "settings-not-recorded-text"
                },
            ),
        },
        left_out: {
            let mut apps = state.not_recorded.clone();
            apps.sort_by_key(|app| app.name.to_lowercase());
            apps
        },
        can_add: state.keep && now.is_some(),
        copy: Row {
            name: word(texts, "settings-copy"),
            text: copy,
        },
        can_copy: state.keep
            && now.is_some()
            && !matches!(copying, Copying::Choosing | Copying::Saving),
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
        Ask::LeaveOut(app) => (
            texts
                .text("ask-not-record", &[("app", Value::Text(app.name))])
                .unwrap_or_default(),
            word(texts, "ask-not-record-text"),
            word(texts, "ask-not-record-button"),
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

    /// 14:32 on a day, UTC.
    const NOW: i64 = 1_766_000_000 / DAY * DAY + 14 * HOUR + 32 * 60;

    #[test]
    fn an_app_is_chosen_once_by_name_and_asked_about() {
        use tasklumen_core::model::AppKey;
        let app = |file: &str, name: &str, kind| AppTotal {
            key: AppKey::of_program(Some("Harbor Labs"), file),
            name: name.into(),
            kind,
            publisher: None,
            cov_s: 60,
            cpu_ms: 1,
            io: 0,
            net: None,
        };
        let apps = [
            app("zed.exe", "zed Notes", AppKind::App),
            app("sync.exe", "Harbor Sync", AppKind::App),
            app("sync.exe", "Harbor Sync", AppKind::App),
            app("others", "31 more", AppKind::Others),
            app("cam.exe", "Camera", AppKind::App),
        ];
        let left = [NotRecorded {
            key: AppKey::of_program(Some("Harbor Labs"), "cam.exe"),
            name: "Camera".into(),
        }];
        let names: Vec<String> = choices(&apps, &left)
            .into_iter()
            .map(|app| app.name)
            .collect();
        assert_eq!(names, ["Harbor Sync", "zed Notes"]);

        let texts = texts();
        let mut state = HistoryState::default();
        let none = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert_eq!(none.not_recorded.name, "Apps that are not recorded");
        assert!(none.not_recorded.text.starts_with("None."));
        assert!(none.can_add && none.left_out.is_empty());
        state.not_recorded = vec![left[0].clone()];
        let one = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert!(
            one.not_recorded
                .text
                .ends_with("kept only in the settings file.")
        );
        assert_eq!(one.left_out, left);
        state.keep = false;
        assert!(!history(&state, Some(NOW), 0, &Copying::Idle, &texts).can_add);

        let asked = question(Ask::LeaveOut(left[0].clone()), &state, &texts);
        assert_eq!(asked.title, "Stop recording Camera?");
        assert_eq!(asked.go, "Stop recording");
        assert_eq!(asked.cancel, "Cancel");
    }

    #[test]
    fn the_copy_says_how_it_went() {
        let texts = texts();
        let state = HistoryState::default();
        let row = |copying| history(&state, Some(NOW), 0, &copying, &texts);
        let idle = row(Copying::Idle);
        assert_eq!(idle.copy.name, "Save a copy");
        assert_eq!(
            idle.copy.text,
            "A file for a table or a program. It goes only where you save it."
        );
        assert!(idle.can_copy);
        assert!(!row(Copying::Choosing).can_copy && !row(Copying::Saving).can_copy);
        assert_eq!(
            row(Copying::Saved("h.json".into(), false)).copy.text,
            "Saved as h.json."
        );
        let table = row(Copying::Saved("h.csv".into(), true)).copy.text;
        assert!(
            table.starts_with("Saved as h.csv. A name that ends in .json"),
            "{table}"
        );
        assert_eq!(
            row(Copying::Failed("Access is denied.".into())).copy.text,
            "The copy was not saved: Access is denied."
        );
        assert_eq!(
            row(Copying::Empty).copy.text,
            "Nothing has been recorded yet."
        );
        let off = HistoryState {
            keep: false,
            ..HistoryState::default()
        };
        assert!(!history(&off, Some(NOW), 0, &Copying::Idle, &texts).can_copy);
    }

    #[test]
    fn a_pause_says_until_when_and_ends_by_itself() {
        let texts = texts();
        let mut state = HistoryState::default();
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert_eq!(group.pause.name, "Pause the history");
        assert_eq!(
            group.pause.text,
            "Nothing is recorded until then. Look back shows a gap."
        );
        assert!(group.can_pause && !group.paused);
        assert!(
            !history(&state, None, 0, &Copying::Idle, &texts).can_pause,
            "no time yet"
        );

        state.paused_until = Some(an_hour_from(NOW));
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert!(group.paused);
        assert_eq!(group.pause.name, "The history is paused until 15:32");
        // Two hours east of UTC it is 17:32 there.
        let east = history(&state, Some(NOW), 2 * HOUR, &Copying::Idle, &texts);
        assert_eq!(east.pause.name, "The history is paused until 17:32");

        state.paused_until = Some(tomorrow_from(NOW, 0));
        assert_eq!(state.paused_until, Some(NOW - NOW % DAY + DAY));
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert_eq!(group.pause.name, "The history is paused until tomorrow");
        // Where it is 1:32 already, tomorrow begins in 22 hours 28 minutes.
        assert_eq!(tomorrow_from(NOW, 11 * HOUR), NOW + 22 * HOUR + 28 * 60);

        // Its end has come, or the history is off: nothing is paused.
        let later = history(&state, Some(NOW + DAY), 0, &Copying::Idle, &texts);
        assert!(!later.paused);
        assert_eq!(later.pause.name, "Pause the history");
        state.keep = false;
        let off = history(&state, Some(NOW), 0, &Copying::Idle, &texts);
        assert!(!off.paused && !off.can_pause);
    }

    #[test]
    fn the_group_says_how_large_the_file_is_and_what_is_chosen() {
        let state = HistoryState {
            file_bytes: Some(15 * 1024 * 1024),
            ..HistoryState::default()
        };
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts());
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
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts());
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
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts());
        assert!(!group.can_delete);
        assert_eq!(group.delete.text, "The deletion is still being finished.");
        state.erasing = Erasing::Done;
        let group = history(&state, Some(NOW), 0, &Copying::Idle, &texts());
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
