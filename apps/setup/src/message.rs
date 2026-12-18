//! What the user reads at the end: what is there now, or what did not work and why.
//!
//! Everything here only chooses texts. So a test can look at every sentence.

use crate::problem::Problem;
use crate::replace::{Now, OffError, OnError, Reason};
use crate::steps::Failed;
use crate::system::{Doing, Question};
use crate::texts::Texts;
use crate::uninstall::Removed;
use std::path::Path;
use tasklumen_ipc::names::{PRODUCT, file};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::registry::Value;
use tasklumen_ipc::win::replacement::{Obstacle, repair_line};
use tasklumen_update::UpdateError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Install,
    Update,
    Mend,
    Remove,
    ReplaceOn,
    ReplaceOff,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Icon {
    #[default]
    Nothing,
    Good,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub icon: Icon,
    pub head: String,
    /// Paragraphs
    pub text: Vec<String>,
    /// The last paragraph, for a terminal. It must be shown on one line: in a text that is written
    /// from the right, Windows puts the signs at the ends of every line in the wrong place. Marks
    /// against that would also be in the copy that the user makes.
    pub command: Option<String>,
    /// One line in English, for a report.
    pub details: Option<String>,
}

/// The names of programs and tools come from other programs, so they can be of any length.
const MOST_LETTERS: usize = 200;

/// Where the app of every user keeps its settings and its history. Setup may have the rights of
/// another account than the one that is signed in, so it names the variable and not a path.
const USER_DATA: &str = r"%LOCALAPPDATA%\Tasklumen";

impl Task {
    /// While it goes on.
    pub fn name(self, texts: &Texts) -> &'static str {
        match self {
            Self::Install => texts.installing,
            Self::Update => texts.updating,
            Self::Mend => texts.mending,
            Self::Remove => texts.removing,
            Self::ReplaceOn | Self::ReplaceOff => texts.replacing,
        }
    }

    fn failed(self, texts: &Texts) -> &'static str {
        match self {
            Self::Install => texts.not_installed,
            Self::Update => texts.not_updated,
            Self::Mend => texts.not_mended,
            Self::Remove => texts.not_removed,
            Self::ReplaceOn => texts.not_replaced,
            Self::ReplaceOff => texts.not_given_back,
        }
    }
}

pub fn doing(texts: &Texts, what: Doing) -> &'static str {
    match what {
        Doing::Copying => texts.copying,
        Doing::Service => texts.service,
        Doing::Launcher => texts.launcher,
        Doing::Closing => texts.closing,
        Doing::Starting => texts.starting,
        Doing::Finishing => texts.finishing,
        Doing::GoingBack => texts.going_back,
        Doing::Removing => texts.taking_away,
    }
}

impl Message {
    fn new(icon: Icon, head: impl Into<String>, text: Vec<String>) -> Self {
        Self {
            icon,
            head: head.into(),
            text,
            command: None,
            details: None,
        }
    }

    pub fn installed(texts: &Texts, version: &AppVersion, another_runs: bool) -> Self {
        let head = texts.fill(texts.installed, &[("version", version.as_str())]);
        if another_runs {
            let text = vec![texts.close_other_first.to_owned()];
            Self::new(Icon::Warning, head, text)
        } else {
            Self::new(Icon::Good, head, vec![texts.in_start_menu.to_owned()])
        }
    }

    pub fn in_order(texts: &Texts, version: &AppVersion) -> Self {
        let head = texts.fill(texts.in_order, &[("version", version.as_str())]);
        Self::new(Icon::Good, head, vec![texts.in_order_text.to_owned()])
    }

    pub fn removed(texts: &Texts, removed: Removed, now: Option<&Now>) -> Self {
        let mut text = Vec::new();
        if removed.data_stays {
            text.push(texts.fill(texts.data_stays, &[("folder", USER_DATA)]));
        }
        if removed.later {
            text.push(texts.later.to_owned());
        }
        text.extend(now.and_then(|now| what_opens(texts, now)));
        Self::new(Icon::Good, texts.removed, text)
    }

    /// Only for the cases in which the user would not expect what opens.
    pub fn given_back(texts: &Texts, now: &Now) -> Option<Self> {
        let text = what_opens(texts, now)?;
        Some(Self::new(Icon::Warning, PRODUCT, vec![text]))
    }

    /// A per-user copy makes no sense beside the one for everybody.
    pub fn for_all_already(texts: &Texts) -> Self {
        let text = vec![texts.for_all_already_text.to_owned()];
        Self::new(Icon::Good, texts.for_all_already, text)
    }

    pub fn misuse(texts: &Texts, details: String) -> Self {
        Self {
            details: Some(details),
            ..Self::new(
                Icon::Error,
                texts.misuse,
                vec![texts.misuse_text.to_owned()],
            )
        }
    }

    pub fn failed(texts: &Texts, task: Task, failed: &Failed) -> Self {
        let mut text = reasons(texts, failed.problem());
        let command = needs_repair_line(failed.problem()).then(repair_line);
        let end = match failed {
            _ if command.is_some() => texts.by_hand,
            Failed::Undone(_) => texts.nothing_changed,
            Failed::Stuck(..) | Failed::Unfinished(_) => texts.unfinished,
        };
        text.push(end.to_owned());
        Self {
            command,
            details: Some(failed.to_string()),
            ..Self::new(Icon::Error, task.failed(texts), text)
        }
    }

    pub fn paragraphs(&self) -> String {
        let all = self.text.iter().chain(&self.command);
        all.map(String::as_str).collect::<Vec<_>>().join("\n\n")
    }
}

/// `None`: Windows Task Manager or the tool from before, as everybody expects.
fn what_opens(texts: &Texts, now: &Now) -> Option<String> {
    let (text, value) = match now {
        Now::TaskManager | Now::Previous(_) => return None,
        Now::PreviousIsGone(value) => (texts.previous_is_gone, value),
        Now::OtherTool(value) => (texts.other_tool_stays, value),
    };
    Some(texts.fill(text, &[("tool", &tool(value))]))
}

/// The other tool may still open, and then nobody has to do anything.
fn needs_repair_line(problem: &Problem) -> bool {
    matches!(
        problem,
        Problem::ReplacementStays(_) | Problem::ReplacementRefused(OnError::NotUndone(..))
    )
}

fn reasons(texts: &Texts, problem: &Problem) -> Vec<String> {
    let one = |text: &str| vec![text.to_owned()];
    match problem {
        Problem::Windows(error) => vec![texts.step_failed.to_owned(), windows_says(texts, *error)],
        Problem::Busy => one(texts.busy),
        Problem::NoAdministrator => one(texts.no_administrator),
        Problem::UnknownJournal(Some(version)) => {
            vec![texts.fill(texts.journal_of, &[("version", version.as_str())])]
        }
        Problem::UnknownJournal(None) => one(texts.journal_of_unknown),
        Problem::UnfinishedSetup => one(texts.unfinished),
        Problem::NotOurs(path) => {
            let path = path.display().to_string();
            vec![texts.fill(texts.not_ours, &[("path", &path)])]
        }
        Problem::BadPayload | Problem::Damaged(_) | Problem::NoPayload | Problem::UnknownOrder => {
            one(texts.damaged)
        }
        Problem::SelfCheck(program, _) => vec![blocked(texts, &name(program))],
        Problem::Service(_) => one(texts.service_is_silent),
        Problem::HeldOpen(path, programs) => vec![held_open(texts, path, programs)],
        Problem::AppStays => one(texts.app_stayed),
        Problem::OtherCopy => one(texts.other_copy),
        Problem::NoUser(_) => one(texts.no_user),
        Problem::NotProven(_) => one(texts.not_proven),
        Problem::ReplacementStays(error) => vec![not_off(texts, error)],
        Problem::ReplacementRefused(OnError::Refused(reason)) => refused(texts, reason),
        Problem::ReplacementRefused(OnError::Undone(error) | OnError::NotUndone(error, _)) => {
            vec![windows_says(texts, *error)]
        }
        Problem::Package(
            UpdateError::OldEpoch | UpdateError::Expired | UpdateError::Stale { .. },
        )
        | Problem::OldEpoch => one(texts.too_old),
        Problem::Package(_) => one(texts.package),
        Problem::NotLocal => one(texts.not_local),
        Problem::NotInstalled => one(texts.only_installed),
        Problem::ElevatedPerUser => one(texts.only_without_administrator),
        Problem::Older(installed) => {
            vec![texts.fill(texts.newer_is_there, &[("installed", installed.as_str())])]
        }
        Problem::Register(..) | Problem::NotAsked | Problem::NoEffect(_) => one(texts.step_failed),
    }
}

fn windows_says(texts: &Texts, error: WinError) -> String {
    texts.fill(texts.windows_says, &[("message", &error.message())])
}

fn blocked(texts: &Texts, file: &str) -> String {
    texts.fill(texts.blocked, &[("file", file)])
}

fn held_open(texts: &Texts, path: &Path, programs: &[String]) -> String {
    let file = name(path);
    if programs.is_empty() {
        return texts.fill(texts.held_open_by_unknown, &[("file", &file)]);
    }
    let programs = clean(&programs.join(", "));
    texts.fill(
        texts.held_open_by,
        &[("programs", &programs), ("file", &file)],
    )
}

fn not_off(texts: &Texts, error: &OffError) -> String {
    match error {
        OffError::Windows(error) => windows_says(texts, *error),
        OffError::WrongProgram(_) => texts.path_filter.to_owned(),
    }
}

fn refused(texts: &Texts, reason: &Reason) -> Vec<String> {
    let text = match reason {
        Reason::NotInstalled => texts.only_installed,
        Reason::UnfinishedSetup => texts.unfinished,
        Reason::BlockedElevated(error) | Reason::BlockedForUser(error) => {
            return vec![blocked(texts, file::LAUNCHER), windows_says(texts, *error)];
        }
        Reason::Obstacle(Obstacle::SafeMode) => texts.safe_mode,
        Reason::Obstacle(Obstacle::UnusualPath) => texts.unusual_path,
        Reason::Obstacle(Obstacle::PathFilter) => texts.path_filter,
        Reason::Obstacle(Obstacle::Policy) => texts.policy,
        Reason::Obstacle(Obstacle::AppLocker) => texts.app_locker,
        Reason::Obstacle(Obstacle::OtherTool(value)) => {
            return vec![texts.fill(texts.other_tool, &[("tool", &tool(value))])];
        }
    };
    vec![text.to_owned()]
}

/// A question and its two buttons, yes and no.
pub struct Asking {
    pub head: &'static str,
    pub text: String,
    pub yes: &'static str,
    pub no: &'static str,
    /// The user may need Windows Task Manager to do what the question wants.
    pub offers_task_manager: bool,
}

pub fn question(texts: &Texts, question: Question) -> Asking {
    let (head, text, yes, no) = match question {
        Question::HeldOpen(path, programs) => (
            texts.held_open,
            held_open(texts, path, programs),
            texts.try_again,
            texts.stop,
        ),
        Question::OtherCopy => (
            texts.other_copy,
            texts.other_copy_text.to_owned(),
            texts.is_closed,
            texts.stop,
        ),
        Question::AppStays => (
            texts.app_stays,
            texts.app_stays_text.to_owned(),
            texts.wait_longer,
            texts.go_on,
        ),
        Question::Older { installed, new } => {
            let values = [("installed", installed.as_str()), ("version", new.as_str())];
            let text = texts.fill(texts.older_text, &values);
            (texts.older, text, texts.install_older, texts.stop)
        }
    };
    Asking {
        head,
        text,
        yes,
        no,
        offers_task_manager: question == Question::AppStays,
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    clean(&name.to_string_lossy())
}

/// What Windows starts. It can be anything, because other programs write it.
fn tool(value: &Value) -> String {
    clean(&value.as_text().unwrap_or_else(|| "?".to_owned()))
}

/// On one line, not longer than the window, and without what nobody can see. Some of that turns the
/// letters after it around, so that a name looks like another one.
fn clean(text: &str) -> String {
    let is_visible = |letter: &char| {
        let is_mark = matches!(
            letter,
            '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        );
        !letter.is_control() && !is_mark
    };
    text.chars().filter(is_visible).take(MOST_LETTERS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::version;
    use tasklumen_update::win::proof::NotProven;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND};

    const ENGLISH: u16 = 0x0409;
    const HEBREW: u16 = 0x040d;

    fn error() -> WinError {
        WinError::new("the error of the test", ERROR_ACCESS_DENIED)
    }

    fn other_tool() -> Value {
        Value::from_text(r"C:\tools\other.exe /start")
    }

    /// Every one, with the same values.
    fn problems() -> Vec<Problem> {
        let path = || r"C:\Program Files\Tasklumen\app-1.4.0\tl.exe".into();
        let stays = || OffError::Windows(error());
        let refused = |reason| Problem::ReplacementRefused(OnError::Refused(reason));
        let obstacle = |obstacle| refused(Reason::Obstacle(obstacle));
        vec![
            Problem::Windows(error()),
            Problem::Busy,
            Problem::NoAdministrator,
            Problem::UnknownJournal(Some(version("9.0.0"))),
            Problem::UnknownJournal(None),
            Problem::UnfinishedSetup,
            Problem::NotOurs(path()),
            Problem::BadPayload,
            Problem::SelfCheck(path(), Some(5)),
            Problem::SelfCheck(path(), None),
            Problem::Register(version("9.0.0"), "a reason".to_owned()),
            Problem::NotAsked,
            Problem::NoEffect(5),
            Problem::Service("a reason".to_owned()),
            Problem::HeldOpen(path(), vec!["reader.exe".to_owned()]),
            Problem::HeldOpen(path(), Vec::new()),
            Problem::AppStays,
            Problem::OtherCopy,
            Problem::NoUser(error()),
            Problem::NotProven(NotProven::NoData),
            Problem::ReplacementStays(stays()),
            Problem::ReplacementStays(OffError::WrongProgram(path())),
            refused(Reason::NotInstalled),
            refused(Reason::UnfinishedSetup),
            refused(Reason::BlockedElevated(error())),
            refused(Reason::BlockedForUser(error())),
            obstacle(Obstacle::SafeMode),
            obstacle(Obstacle::UnusualPath),
            obstacle(Obstacle::PathFilter),
            obstacle(Obstacle::Policy),
            obstacle(Obstacle::AppLocker),
            obstacle(Obstacle::OtherTool(other_tool())),
            Problem::ReplacementRefused(OnError::Undone(error())),
            Problem::ReplacementRefused(OnError::NotUndone(error(), stays())),
            Problem::Package(UpdateError::UnknownKey),
            Problem::Package(UpdateError::Expired),
            Problem::NotLocal,
            Problem::NotInstalled,
            Problem::Older(version("9.0.0")),
            Problem::OldEpoch,
            Problem::UnknownOrder,
            Problem::ElevatedPerUser,
            Problem::Damaged(path()),
            Problem::NoPayload,
        ]
    }

    /// A person can read this: whole sentences, and every value in its place.
    #[track_caller]
    fn check(message: &Message) {
        for text in [&message.head].into_iter().chain(&message.text) {
            assert!(!text.trim().is_empty(), "{message:?}");
            assert!(!text.contains(['{', '}']), "{text}");
        }
        assert!(
            !message.head.ends_with('.') || message.text.is_empty(),
            "{}",
            message.head
        );
    }

    #[test]
    fn every_problem_has_words_in_every_language() {
        for texts in [ENGLISH, HEBREW].map(Texts::of) {
            for problem in problems() {
                for failed in [
                    Failed::Undone(problem.clone()),
                    Failed::Stuck(problem.clone(), Problem::AppStays.into()),
                    Failed::Unfinished(problem.clone()),
                ] {
                    let message = Message::failed(texts, Task::Install, &failed);
                    check(&message);
                    // The reason comes first, and then what the user can do or need not do.
                    assert!(message.text.len() > 1, "{message:?}");
                    let details = message.details.unwrap();
                    assert!(details.is_ascii() && !details.contains('\n'), "{details}");
                }
            }
        }
    }

    #[test]
    fn a_file_is_named_without_its_folder() {
        // The folder could say who uses this PC, and people send these texts to others.
        for problem in problems() {
            let is_about_a_path = matches!(problem, Problem::NotOurs(_));
            let message = Message::failed(Texts::of(ENGLISH), Task::Mend, &problem.into());
            let text = format!("{} {}", message.paragraphs(), message.details.unwrap());
            let has_path = text.contains(r"Tasklumen\app-");
            assert!(
                !has_path || is_about_a_path || text.contains("starts"),
                "{text}"
            );
        }
    }

    #[test]
    fn the_repair_line_stands_alone() {
        let stays = Problem::ReplacementStays(OffError::Windows(error()));
        let failed = Failed::Undone(stays);
        for texts in [ENGLISH, HEBREW].map(Texts::of) {
            let message = Message::failed(texts, Task::Remove, &failed);
            assert!(
                message
                    .paragraphs()
                    .ends_with(&format!("\n\n{}", repair_line()))
            );
            assert_eq!(message.command, Some(repair_line()));
            assert!(!message.text.contains(&texts.nothing_changed.to_owned()));
        }
        // Without a wrong value in the registry nobody needs it.
        let refused = Problem::ReplacementRefused(OnError::Undone(error()));
        let message = Message::failed(Texts::of(ENGLISH), Task::ReplaceOn, &refused.into());
        assert_eq!(message.command, None);
    }

    #[test]
    fn the_user_hears_of_what_he_does_not_expect() {
        let texts = Texts::of(ENGLISH);
        let expected = [Now::TaskManager, Now::Previous(other_tool())];
        let unexpected = [
            Now::PreviousIsGone(other_tool()),
            Now::OtherTool(other_tool()),
        ];
        let removed = |now: &Now| {
            let removed = Removed {
                data_stays: false,
                later: false,
            };
            Message::removed(texts, removed, Some(now))
        };
        for now in &expected {
            assert_eq!(Message::given_back(texts, now), None);
            assert!(removed(now).text.is_empty());
        }
        for now in &unexpected {
            let message = Message::given_back(texts, now).unwrap();
            check(&message);
            assert!(message.text[0].contains(r"C:\tools\other.exe /start"));
            assert_eq!(removed(now).text, message.text);
        }
        let removed = Removed {
            data_stays: true,
            later: true,
        };
        let message = Message::removed(texts, removed, None);
        check(&message);
        assert!(message.text.len() == 2 && message.text[0].contains(USER_DATA));
    }

    #[test]
    fn a_name_from_another_program_fits_into_the_window() {
        let name = format!("a\n\u{202e}\tb{}", "x".repeat(5000));
        let programs = [name];
        for texts in [ENGLISH, HEBREW].map(Texts::of) {
            let asking = question(
                texts,
                Question::HeldOpen(Path::new(r"C:\a\tl.exe"), &programs),
            );
            assert!(asking.text.contains("tl.exe") && asking.text.len() < 1000);
            assert!(
                !asking.text.contains(['\n', '\t', '\u{202e}']),
                "{}",
                asking.text
            );
        }
    }

    #[test]
    fn every_question_can_be_answered() {
        let (installed, new) = (version("2.0.0"), version("1.4.0"));
        for texts in [ENGLISH, HEBREW].map(Texts::of) {
            for one in [
                Question::HeldOpen(Path::new("tl.exe"), &[]),
                Question::OtherCopy,
                Question::AppStays,
                Question::Older {
                    installed: &installed,
                    new: &new,
                },
            ] {
                let asking = question(texts, one);
                let all = [asking.head, &asking.text, asking.yes, asking.no];
                assert!(
                    all.iter()
                        .all(|text| !text.contains('{') && !text.is_empty())
                );
                assert_ne!(asking.yes, asking.no);
                assert_eq!(asking.offers_task_manager, one == Question::AppStays);
            }
        }
    }

    #[test]
    fn scripts_can_tell_the_cases_apart() {
        use tasklumen_ipc::names::exit;
        for problem in problems() {
            let expected = match problem {
                Problem::OtherCopy | Problem::Busy => exit::IN_USE,
                Problem::NoAdministrator => exit::NEEDS_ADMINISTRATOR,
                _ => exit::FAILED_AND_UNDONE,
            };
            assert_eq!(problem.exit_code(), expected);
        }
        let missing = WinError::new("look", ERROR_FILE_NOT_FOUND);
        assert_eq!(Problem::from(missing).exit_code(), 1);
    }
}
