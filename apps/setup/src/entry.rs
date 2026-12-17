//! What Windows knows about Tasklumen besides its files: the entry in Settings > Apps, and the name
//! under which the service writes to the event log.

use std::path::Path;
use tasklumen_ipc::names::{PRODUCT, arg, event, file, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use windows::Win32::System::Registry::REG_EXPAND_SZ;

/// Whether the user wants Tasklumen to look for new versions: 1 or 0. Setup cannot write the
/// settings of the app, so the app reads this until it has an answer of its own.
const UPDATE_CHECK: &str = "UpdateCheck";

/// The version that is installed.
pub const VERSION: &str = "DisplayVersion";

/// The same as in the list of winget, which recognises an installed program by it.
const PUBLISHER: &str = "Solvaris";

/// Error, warning and information.
const ALL_TYPES: u32 = 7;

/// An entry in Settings > Apps.
pub struct Entry<'a> {
    pub version: &'a AppVersion,
    pub folder: &'a Path,
    /// All files together, in bytes.
    pub size: u64,
    pub commands: Commands<'a>,
}

pub enum Commands<'a> {
    /// The installed copy. Its setup program does everything.
    Setup(&'a Path),
    /// A per-user copy has no setup program. The app removes itself.
    App(&'a Path),
}

/// Writes the entry over an older one. What else is in it stays, such as the answer about looking
/// for new versions.
pub fn write(root: &impl Registry, entry: &Entry) -> Result<()> {
    let text = |text: &str| Value::from_text(text);
    let path = |path: &Path| text(&path.display().to_string());
    let line = |program: &Path, words: &[&str]| {
        text(&format!("\"{}\" {}", program.display(), words.join(" ")))
    };
    let kilobytes = u32::try_from(entry.size.div_ceil(1024)).unwrap_or(u32::MAX);
    let mut values = vec![
        ("DisplayName", text(PRODUCT)),
        (VERSION, text(entry.version.as_str())),
        ("Publisher", text(PUBLISHER)),
        ("InstallLocation", path(entry.folder)),
        ("EstimatedSize", Value::from_number(kilobytes)),
        ("URLInfoAbout", text(env!("CARGO_PKG_REPOSITORY"))),
    ];
    values.extend(match entry.commands {
        Commands::Setup(setup) => vec![
            ("DisplayIcon", path(&entry.folder.join(file::LAUNCHER))),
            ("UninstallString", line(setup, &[arg::REMOVE])),
            (
                "QuietUninstallString",
                line(setup, &[arg::REMOVE, arg::SILENT]),
            ),
            // The button "Modify".
            ("ModifyPath", line(setup, &[arg::REPAIR])),
        ],
        Commands::App(app) => vec![
            ("DisplayIcon", path(app)),
            ("UninstallString", line(app, &[arg::UNINSTALL])),
            (
                "QuietUninstallString",
                line(app, &[arg::UNINSTALL, arg::SILENT]),
            ),
            ("NoModify", Value::from_number(1)),
            ("NoRepair", Value::from_number(1)),
        ],
    });
    root.create_key(registry::UNINSTALL, Lasting::Always)?;
    for (name, value) in values {
        root.write(registry::UNINSTALL, name, &value)?;
    }
    Ok(())
}

/// Only at a first install, and only if somebody has answered.
pub fn write_answer(root: &impl Registry, update_check: bool) -> Result<()> {
    let value = Value::from_number(u32::from(update_check));
    root.write(registry::UNINSTALL, UPDATE_CHECK, &value)
}

pub fn remove(root: &impl Registry) -> Result<()> {
    remove_key(root, registry::UNINSTALL)
}

pub fn write_event_source(machine: &impl Registry) -> Result<()> {
    let mut messages = Value::from_text(event::MESSAGE_FILE);
    // The path contains a variable.
    messages.kind = REG_EXPAND_SZ.0;
    let types = Value::from_number(ALL_TYPES);
    machine.create_key(registry::EVENT_SOURCE, Lasting::Always)?;
    machine.write(
        registry::EVENT_SOURCE,
        registry::EVENT_MESSAGE_FILE,
        &messages,
    )?;
    machine.write(registry::EVENT_SOURCE, registry::TYPES_SUPPORTED, &types)
}

pub fn remove_event_source(machine: &impl Registry) -> Result<()> {
    remove_key(machine, registry::EVENT_SOURCE)
}

/// Deletes a key with everything in it. Only for keys that belong to nobody else.
pub fn remove_key(root: &impl Registry, key: &str) -> Result<()> {
    for name in root.keys(key)? {
        remove_key(root, &format!(r"{key}\{name}"))?;
    }
    for name in root.values(key)? {
        root.delete(key, &name)?;
    }
    root.delete_empty_key(key).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::testing::FakeRegistry;

    const KEY: &str = registry::UNINSTALL;

    fn write_version(root: &FakeRegistry, version: &str) {
        let folder = Path::new(r"C:\Program Files\Tasklumen");
        let entry = Entry {
            version: &AppVersion::new(version).unwrap(),
            folder,
            size: 10_241,
            commands: Commands::Setup(&folder.join("app-1.4.0").join(file::SETUP)),
        };
        write(root, &entry).unwrap();
    }

    #[test]
    fn settings_can_start_every_command() {
        let root = FakeRegistry::new();
        write_version(&root, "1.4.0");
        let text = |name| root.text(KEY, name).unwrap().unwrap();
        let setup = r#""C:\Program Files\Tasklumen\app-1.4.0\tasklumen-setup.exe""#;
        assert_eq!(text("UninstallString"), format!("{setup} uninstall"));
        assert_eq!(
            text("QuietUninstallString"),
            format!("{setup} uninstall --silent")
        );
        assert_eq!(text("ModifyPath"), format!("{setup} repair"));
        assert_eq!(root.number(KEY, "EstimatedSize"), Ok(Some(11)));
    }

    #[test]
    fn an_update_keeps_the_answer_of_the_user() {
        let root = FakeRegistry::new();
        write_version(&root, "1.3.2");
        write_answer(&root, false).unwrap();
        write_version(&root, "1.4.0");
        assert_eq!(root.number(KEY, "UpdateCheck"), Ok(Some(0)));
        assert_eq!(
            root.text(KEY, "DisplayVersion"),
            Ok(Some("1.4.0".to_owned()))
        );

        remove(&root).unwrap();
        assert_eq!(root.values(KEY), Ok(Vec::new()));
        assert!(root.create_key(KEY, Lasting::Always).unwrap());
    }
}
