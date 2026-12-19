//! The settings of the user, in `settings.json` beside the history (`contracts.md` 10).
//!
//! The file is read once the start is settled, and written by a thread of its own after each
//! change: first a new file, then it takes the place of the old one, so that a crash never leaves
//! half a file. A file that cannot be read means the defaults; the next change writes a good one.
//! Whatever a newer version wrote and this one does not know stays in the file.

use crate::files;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Read as _},
    path::Path,
    sync::Arc,
    thread,
};
use tasklumen_core::{
    history::{KEEP_DAYS, NotRecorded},
    model::AppKey,
};

/// In the folder of the files of the user.
const FILE: &str = "settings.json";
/// A larger file is not read (`contracts.md` 5.2).
const MOST: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) history: History,
    /// What a newer version wrote.
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct History {
    pub(crate) keep: bool,
    /// One of [`KEEP_DAYS`].
    pub(crate) keep_days: u32,
    /// Until when nothing is recorded, in seconds since 1970, UTC. So a pause lasts also when
    /// Tasklumen starts again before its end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) paused_until: Option<i64>,
    /// The apps that are recorded only in the sum of all others, with the names that Settings
    /// shows: the one place that keeps them (`rules.md` 8).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) not_recorded: Vec<App>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

/// An app in the list of those that are not recorded. The key stays text here, so that one that
/// cannot be read loses only itself, not the whole file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct App {
    pub(crate) key: String,
    pub(crate) name: String,
}

impl History {
    /// The list as the history knows it. What is not the key of an app is left out.
    pub(crate) fn not_recorded(&self) -> Vec<NotRecorded> {
        let read = |app: &App| {
            Some(NotRecorded {
                key: AppKey::try_from(Arc::<str>::from(app.key.as_str())).ok()?,
                name: app.name.clone(),
            })
        };
        self.not_recorded.iter().filter_map(read).collect()
    }

    pub(crate) fn set_not_recorded(&mut self, apps: &[NotRecorded]) {
        let write = |app: &NotRecorded| App {
            key: app.key.to_string(),
            name: app.name.clone(),
        };
        self.not_recorded = apps.iter().map(write).collect();
    }
}

impl Default for History {
    fn default() -> Self {
        Self {
            keep: true,
            keep_days: 30,
            paused_until: None,
            not_recorded: Vec::new(),
            others: Map::new(),
        }
    }
}

/// `None` until the start is settled: until then the defaults count, and nothing is written.
static CURRENT: Mutex<Option<Settings>> = Mutex::new(None);
/// One write at a time. Each one writes the newest settings.
static WRITING: Mutex<()> = Mutex::new(());

/// Reads the file. Call it once, once the start is settled.
pub(crate) fn load() -> Settings {
    let settings = files::folder()
        .map(|folder| read(&folder.join(FILE)))
        .unwrap_or_default();
    *CURRENT.lock() = Some(settings.clone());
    settings
}

/// The settings as they are now.
pub(crate) fn current() -> Settings {
    CURRENT.lock().clone().unwrap_or_default()
}

/// Changes the settings, and writes them on a thread of its own. Before [`load`] it changes
/// nothing and says `false`, so that the defaults never overwrite a file that was not read.
pub(crate) fn change(how: impl FnOnce(&mut Settings)) -> bool {
    {
        let mut current = CURRENT.lock();
        let Some(settings) = current.as_mut() else {
            return false;
        };
        how(settings);
    }
    let write = || {
        let _one = WRITING.lock();
        let (Some(folder), Some(settings)) = (files::folder(), CURRENT.lock().clone()) else {
            return;
        };
        if let Err(error) = write(&folder, &settings) {
            eprintln!("The settings were not saved: {error}");
        }
    };
    if let Err(error) = thread::Builder::new().name("settings".into()).spawn(write) {
        eprintln!("The settings were not saved: {error}");
    }
    true
}

fn read(file: &Path) -> Settings {
    let mut text = String::new();
    let read = fs::File::open(file).and_then(|file| file.take(MOST + 1).read_to_string(&mut text));
    match read {
        Ok(size) if size as u64 <= MOST => parse(&text),
        Ok(_) => {
            eprintln!("The settings file is too large; the defaults count.");
            Settings::default()
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            eprintln!("The settings file cannot be read; the defaults count: {error}");
            Settings::default()
        }
    }
}

fn parse(text: &str) -> Settings {
    let mut settings: Settings = serde_json::from_str(text).unwrap_or_else(|error| {
        eprintln!("The settings file is damaged; the defaults count: {error}");
        Settings::default()
    });
    if !KEEP_DAYS.contains(&settings.history.keep_days) {
        settings.history.keep_days = History::default().keep_days;
    }
    settings
}

fn write(folder: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let new = folder.join(format!("{FILE}.new"));
    fs::write(&new, text)?;
    // Replaces the old file in one step.
    fs::rename(&new, folder.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_damaged_or_large_file_means_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE);
        assert_eq!(read(&file), Settings::default());
        fs::write(&file, "{ \"history\": ").unwrap();
        assert_eq!(read(&file), Settings::default());
        let large = format!("{{ \"x\": \"{}\" }}", "a".repeat(MOST as usize));
        fs::write(&file, large).unwrap();
        assert_eq!(read(&file), Settings::default());
        assert!(History::default().keep);
    }

    #[test]
    fn a_length_that_is_not_offered_becomes_the_default() {
        let settings = parse(r#"{ "history": { "keep": false, "keep_days": 3 } }"#);
        assert!(!settings.history.keep);
        assert_eq!(settings.history.keep_days, 30);
        assert_eq!(settings.history.paused_until, None);
        let paused = parse(r#"{ "history": { "paused_until": 1766003600 } }"#);
        assert_eq!(paused.history.paused_until, Some(1_766_003_600));
    }

    #[test]
    fn a_key_that_cannot_be_read_loses_only_itself() {
        let text = r#"{ "history": { "keep_days": 7, "not_recorded": [
            { "key": "exe:harbor labs/harborsync.exe", "name": "Harbor Sync" },
            { "key": "C:\\Users\\x\\a.exe", "name": "A" } ] } }"#;
        let settings = parse(text);
        assert_eq!(settings.history.keep_days, 7);
        let apps = settings.history.not_recorded();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].key.as_str(), "exe:harbor labs/harborsync.exe");
        assert_eq!(apps[0].name, "Harbor Sync");

        let mut history = History::default();
        history.set_not_recorded(&apps);
        let saved = serde_json::to_value(&history).unwrap();
        assert_eq!(saved["not_recorded"][0]["name"], "Harbor Sync");
        let none = serde_json::to_value(History::default()).unwrap();
        assert!(
            none.get("not_recorded").is_none(),
            "an empty list is not written"
        );
    }

    #[test]
    fn what_a_newer_version_wrote_stays_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let text = r#"{ "theme": "dusk", "history": { "keep_days": 7, "pause": 5 } }"#;
        let mut settings = parse(text);
        assert_eq!(settings.history.keep_days, 7);
        settings.history.keep = false;
        write(folder.path(), &settings).unwrap();
        let saved: Value =
            serde_json::from_str(&fs::read_to_string(folder.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(saved["theme"], "dusk");
        assert_eq!(saved["history"]["pause"], 5);
        assert_eq!(saved["history"]["keep"], false);
        assert_eq!(read(&folder.path().join(FILE)), settings);
        // The new file took the place of the old one.
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
