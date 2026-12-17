//! The installed copy: its folders, the version in use, and whether a program belongs to it.

use super::error::Result;
use super::file::{FileId, is_plain, open_to_look};
use super::folders;
use super::registry::Registry;
use crate::names::{PRODUCT, file, registry};
use crate::version::AppVersion;
use std::path::{Path, PathBuf};

/// The place of the installed copy, whether or not one is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    folder: PathBuf,
}

impl Install {
    /// Always in the folder for programs of this PC. Nobody can choose another one, because there
    /// Windows itself keeps normal users from changing anything.
    pub fn of_this_pc() -> Result<Self> {
        Ok(Self::at(folders::program_files()?.join(PRODUCT)))
    }

    /// For a program that knows the folder from its own path, and for tests.
    pub fn at(folder: PathBuf) -> Self {
        Self { folder }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn launcher(&self) -> PathBuf {
        self.folder.join(file::LAUNCHER)
    }

    pub fn version_folder(&self, version: &AppVersion) -> PathBuf {
        self.folder.join(version.folder())
    }

    /// The version in use, if this is a whole installation: setup has finished its first run, and
    /// the app of that version is there. Then a per-user copy gives way to it.
    pub fn in_use(&self, machine: &impl Registry) -> Result<Option<AppVersion>> {
        let folder = machine.text(registry::MACHINE, registry::INSTALL_DIR)?;
        if folder.is_none_or(|folder| !self.folder.as_os_str().eq_ignore_ascii_case(folder)) {
            return Ok(None);
        }
        Ok(current_version(machine)?.filter(|version| {
            let app = self.version_folder(version).join(file::APP);
            open_to_look(&app).and_then(|app| is_plain(&app)) == Ok(true)
        }))
    }

    /// The version to which this program belongs: it is one of `names`, directly in the folder of
    /// a version. `None` also if that cannot be found out.
    ///
    /// This says which file it is. It does not say that the code inside the running program is
    /// ours: another program of the same user can change that.
    pub fn version_of(&self, image: &Path, names: &[&str]) -> Option<AppVersion> {
        let folder = image.parent()?;
        let name = image.file_name()?.to_str()?;
        let name = names.iter().find(|ours| name.eq_ignore_ascii_case(ours))?;
        let version = AppVersion::of_folder(folder.file_name()?.to_str()?)?;
        // The path has only told us where to look. The same file could also have a second name
        // somewhere else, so the folder counts as well.
        let ours = self.version_folder(&version);
        let same = |a: &Path, b: &Path| Some(FileId::of_path(a).ok()? == FileId::of_path(b).ok()?);
        (same(folder, &ours)? && same(image, &ours.join(name))?).then_some(version)
    }
}

/// The version that setup has switched to. `None`: nothing is installed.
pub fn current_version(machine: &impl Registry) -> Result<Option<AppVersion>> {
    let version = machine.text(registry::MACHINE, registry::CURRENT_VERSION)?;
    Ok(version.and_then(|version| AppVersion::new(&version).ok()))
}

/// Whether a setup is at work or was interrupted. Until it has finished or gone back, nobody may
/// change what the version before could not read.
pub fn is_unfinished(machine: &impl Registry) -> Result<bool> {
    let journal = machine.text(registry::SETUP, registry::JOURNAL)?;
    Ok(journal.is_some_and(|journal| !journal.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::registry::{Lasting, Value};
    use crate::win::testing::FakeRegistry;
    use std::fs;

    #[test]
    fn only_a_program_in_a_version_folder_is_ours() {
        let folder = tempfile::tempdir().unwrap();
        let place = |path: &str| folder.path().join(path);
        for path in [r"ours\app-1.2.3\deeper", r"ours\other", r"theirs\app-1.2.3"] {
            fs::create_dir_all(place(path)).unwrap();
        }
        for path in [
            r"ours\app-1.2.3\tasklumen.exe",
            r"ours\app-1.2.3\other.exe",
            r"ours\app-1.2.3\deeper\tasklumen.exe",
            r"ours\tasklumen.exe",
            r"ours\other\tasklumen.exe",
            r"theirs\app-1.2.3\tasklumen.exe",
        ] {
            fs::write(place(path), "same").unwrap();
        }
        // The very same file with a second name in a foreign folder.
        fs::hard_link(
            place(r"ours\app-1.2.3\tasklumen.exe"),
            place(r"theirs\app-1.2.3\tl.exe"),
        )
        .unwrap();

        let install = Install::at(place("ours"));
        let names = [file::APP, file::CLI];
        let found = |path: &str| install.version_of(&place(path), &names);
        let version = AppVersion::new("1.2.3").unwrap();
        assert_eq!(
            found(r"ours\app-1.2.3\tasklumen.exe"),
            Some(version.clone())
        );
        // Another way to the same place.
        assert_eq!(
            found(r"theirs\..\OURS\APP-1.2.3\TaskLumen.EXE"),
            Some(version)
        );
        for path in [
            r"ours\app-1.2.3\other.exe",
            r"ours\app-1.2.3\tl.exe",
            r"ours\app-1.2.3\deeper\tasklumen.exe",
            r"ours\tasklumen.exe",
            r"ours\other\tasklumen.exe",
            r"theirs\app-1.2.3\tasklumen.exe",
            r"theirs\app-1.2.3\tl.exe",
        ] {
            assert_eq!(found(path), None, "{path}");
        }
        assert_eq!(install.version_of(Path::new("tasklumen.exe"), &names), None);
        assert_eq!(install.version_of(Path::new(""), &names), None);
    }

    #[test]
    fn a_version_that_is_none_is_not_used() {
        let machine = FakeRegistry::new();
        assert_eq!(current_version(&machine), Ok(None));
        machine
            .create_key(registry::MACHINE, Lasting::Always)
            .unwrap();
        let read = |value: &Value| {
            let name = registry::CURRENT_VERSION;
            machine.write(registry::MACHINE, name, value).unwrap();
            current_version(&machine)
        };
        let version = AppVersion::new("1.4.0").unwrap();
        assert_eq!(read(&Value::from_text("1.4.0")), Ok(Some(version)));
        assert_eq!(read(&Value::from_text(r"1.4.0\..\..\x")), Ok(None));
        assert_eq!(read(&Value::from_text("")), Ok(None));
        assert!(read(&Value::from_number(1)).is_err());
    }

    #[test]
    fn half_an_installation_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let install = Install::at(folder.path().to_owned());
        let version = AppVersion::new("1.4.0").unwrap();
        let machine = FakeRegistry::new();
        assert_eq!(install.in_use(&machine), Ok(None));
        let key = registry::MACHINE;
        machine.create_key(key, Lasting::Always).unwrap();
        let write = |name, text: &str| machine.write(key, name, &Value::from_text(text)).unwrap();
        write(registry::INSTALL_DIR, folder.path().to_str().unwrap());
        assert_eq!(install.in_use(&machine), Ok(None));
        write(registry::CURRENT_VERSION, "1.4.0");
        assert_eq!(install.in_use(&machine), Ok(None));

        let app = install.version_folder(&version).join(file::APP);
        fs::create_dir_all(&app).unwrap();
        assert_eq!(install.in_use(&machine), Ok(None));
        fs::remove_dir(&app).unwrap();
        fs::write(&app, "app").unwrap();
        assert_eq!(install.in_use(&machine), Ok(Some(version)));
        // Somebody has installed it in another place by hand.
        write(registry::INSTALL_DIR, r"C:\Tasklumen");
        assert_eq!(install.in_use(&machine), Ok(None));
    }

    #[test]
    fn a_journal_with_something_in_it_is_unfinished_work() {
        let machine = FakeRegistry::new();
        assert_eq!(is_unfinished(&machine), Ok(false));
        machine
            .create_key(registry::SETUP, Lasting::Always)
            .unwrap();
        for (journal, expected) in [("", false), ("1|upgrade|5|1.3.2|1.4.0", true), ("?", true)] {
            let value = Value::from_text(journal);
            machine
                .write(registry::SETUP, registry::JOURNAL, &value)
                .unwrap();
            assert_eq!(is_unfinished(&machine), Ok(expected), "{journal}");
        }
    }
}
