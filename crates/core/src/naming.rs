//! What a row inside an app is called.
//!
//! A browser starts one program file dozens of times. All these rows would have the same name, so
//! a row says what its process is for.

use crate::model::{ProcId, ProcRow, ProcSnapshot, Snapshot};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowName {
    /// The title of one of its windows, and how many more it has. Only for the screen, because a
    /// title can hold private text. The window of a browser has the name of the page in front, so
    /// [`Role::Main`] comes before this.
    Window {
        title: Arc<str>,
        more: usize,
    },
    /// The services that run in it, by their names for people.
    Services(Vec<Arc<str>>),
    Role(Role),
    /// The description of the program file, or else the name of the file.
    Program(Arc<str>),
}

impl RowName {
    /// `None` if the snapshot has no such process.
    ///
    /// The command line and the description are columns that are read only for the rows on the
    /// screen. Without them the name of the file has to do.
    pub fn of(snapshot: &Snapshot, id: ProcId) -> Option<Self> {
        let procs = snapshot.procs.get()?;
        let row = procs.get(id)?;
        if is_main(procs, row) {
            return Some(Self::Role(Role::Main));
        }

        let windows = snapshot.windows.get();
        let mut titles = windows
            .iter()
            .flat_map(|windows| &windows.tops)
            .filter(|window| window.id == id && !window.flags.tool && !window.flags.owned)
            .map(|window| window.title.clone());
        if let Some(title) = titles.next() {
            let more = titles.count();
            return Some(Self::Window { title, more });
        }

        let services = snapshot.services.get();
        let services: Vec<_> = services
            .into_iter()
            .flatten()
            .filter(|service| service.proc == Some(id))
            .map(|service| service.display_name.clone())
            .collect();
        if !services.is_empty() {
            return Some(Self::Services(services));
        }

        let slow = row.slow.as_deref();
        let role = slow.and_then(|slow| Role::of(slow.command_line.value()?));
        if let Some(role) = role {
            return Some(Self::Role(role));
        }
        let description = slow.and_then(|slow| slow.description.value());
        let name = description.filter(|text| !text.trim().is_empty());
        Some(Self::Program(name.unwrap_or(&row.name).clone()))
    }
}

/// Whether it started another process of the same program in this app, and was not itself started by
/// such a process. Without it the whole app ends.
fn is_main(procs: &ProcSnapshot, row: &ProcRow) -> bool {
    let same = |other: &ProcRow| other.group == row.group && other.name == row.name;
    let parent = row.parent.and_then(|id| procs.get(id));
    let mut others = procs.rows.iter();
    !parent.is_some_and(same) && others.any(|other| other.parent == Some(row.id) && same(other))
}

/// The part of the work that a process does for its app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Role {
    /// Started the others. [`RowName::of`] finds it; no command line says so.
    Main,
    /// Shows a page, or another part of what the user sees.
    Page,
    Extension,
    Graphics,
    Network,
    Storage,
    Audio,
    Video,
    Printing,
    CrashReports,
    /// Something that has no better name.
    Helper,
}

impl Role {
    pub const ALL: &[Self] = &[
        Self::Main,
        Self::Page,
        Self::Extension,
        Self::Graphics,
        Self::Network,
        Self::Storage,
        Self::Audio,
        Self::Video,
        Self::Printing,
        Self::CrashReports,
        Self::Helper,
    ];

    /// The name of the message in the translations.
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "role-main",
            Self::Page => "role-page",
            Self::Extension => "role-extension",
            Self::Graphics => "role-graphics",
            Self::Network => "role-network",
            Self::Storage => "role-storage",
            Self::Audio => "role-audio",
            Self::Video => "role-video",
            Self::Printing => "role-printing",
            Self::CrashReports => "role-crash-reports",
            Self::Helper => "role-helper",
        }
    }

    /// What the command line says about it. Chromium, and every app that is built with it, passes
    /// `--type=`. In Firefox the last word is the kind. Others say nothing, and so does the process
    /// that started them all.
    ///
    /// Only this answer may be kept. A command line can hold names of files, addresses and even
    /// passwords.
    pub fn of(command_line: &str) -> Option<Self> {
        let words = || {
            let words = command_line.split_whitespace();
            words.map(|word| word.trim_matches('"'))
        };
        let has = |name| words().any(|word| word == name);
        let value = |name| words().find_map(|word| word.strip_prefix(name));

        if let Some(kind) = value("--type=") {
            return Some(match kind {
                "renderer" if has("--extension-process") => Self::Extension,
                "renderer" => Self::Page,
                "gpu-process" => Self::Graphics,
                "crashpad-handler" => Self::CrashReports,
                _ => {
                    let service = value("--utility-sub-type=").unwrap_or_default();
                    match service.split('.').next() {
                        Some("network") => Self::Network,
                        Some("storage") => Self::Storage,
                        Some("audio") => Self::Audio,
                        Some("video_capture" | "media") => Self::Video,
                        Some("printing") => Self::Printing,
                        _ => Self::Helper,
                    }
                }
            });
        }
        has("-contentproc").then(|| match words().next_back() {
            Some("tab") => Self::Page,
            Some("gpu") => Self::Graphics,
            Some("socket") => Self::Network,
            Some("rdd") => Self::Video,
            _ => Self::Helper,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_command_line_says_what_a_process_is_for() {
        for (arguments, role) in [
            ("--type=renderer --lang=he --renderer-id=7", Role::Page),
            ("--type=renderer --extension-process", Role::Extension),
            ("--type=gpu-process --gpu-preferences=x", Role::Graphics),
            (
                "--type=utility --utility-sub-type=network.mojom.NetworkService",
                Role::Network,
            ),
            (
                "--type=utility --utility-sub-type=storage.mojom.StorageService",
                Role::Storage,
            ),
            (
                "--type=utility --utility-sub-type=video_capture.mojom.VideoCaptureService",
                Role::Video,
            ),
            (
                "--type=utility --utility-sub-type=node.mojom.NodeService",
                Role::Helper,
            ),
            ("--type=utility", Role::Helper),
            ("--type=crashpad-handler /prefetch:4", Role::CrashReports),
            ("\"--type=renderer\"", Role::Page),
            ("-contentproc -isForBrowser - {0} 4711 5 tab", Role::Page),
            ("-contentproc - {0} 4711 1 gpu", Role::Graphics),
            ("-contentproc - {0} 4711 2 utility", Role::Helper),
        ] {
            let line = format!(r#""C:\Program Files\App\app.exe" {arguments}"#);
            assert_eq!(Role::of(&line), Some(role), "{arguments}");
        }
    }

    #[test]
    fn other_programs_have_no_role() {
        for line in [
            "",
            r#""C:\Program Files\App\app.exe""#,
            "app.exe --embedded-browser-webview=1",
            "app.exe https://example.com/?a=--type=renderer",
            "app.exe --typeface=renderer",
            r"app.exe C:\notes\tab",
        ] {
            assert_eq!(Role::of(line), None, "{line}");
        }
    }

    #[test]
    fn every_role_has_a_message_of_its_own() {
        let names: HashSet<_> = Role::ALL.iter().map(|role| role.name()).collect();
        assert_eq!(names.len(), Role::ALL.len());
        assert!(names.iter().all(|name| name.starts_with("role-")));
    }
}
