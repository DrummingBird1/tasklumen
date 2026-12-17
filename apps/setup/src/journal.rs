//! What setup is doing, for the next run if this one does not end.
//!
//! It is one value in the registry, such as `1|upgrade|5|1.3.2|1.4.0`: format, operation, step, old
//! version, new version. It is written and saved before a step begins, and is empty while nothing
//! is open.

use crate::problem::Problem;
use std::fmt;
use std::str::FromStr;
use tasklumen_ipc::names::registry;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    pub operation: Operation,
    /// The step that has begun. Nobody knows how far it came.
    pub step: u8,
    /// `None`: there was none. That is a first install.
    pub old: Option<AppVersion>,
    /// `None`: there will be none.
    pub new: Option<AppVersion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Install,
    Upgrade,
    /// The way back from one of the two.
    Undo,
    Uninstall,
}

/// What the next run of setup has to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Undo this step and those before it.
    GoBack(u8),
    /// The new version is in place and has to prove itself.
    Continue,
    /// The new version has proven itself.
    Finish,
    /// Remove everything that a first install has written.
    RemoveInstall,
    Uninstall,
}

/// The first field. A setup that does not know it changes nothing.
const FORMAT: &str = "1";

const OPERATIONS: [(Operation, &str); 4] = [
    (Operation::Install, "install"),
    (Operation::Upgrade, "upgrade"),
    (Operation::Undo, "undo"),
    (Operation::Uninstall, "uninstall"),
];

impl Journal {
    /// `None`: nothing is open. [`Problem::UnknownJournal`]: a newer setup has written it, or it
    /// is damaged.
    pub fn read(machine: &impl Registry) -> std::result::Result<Option<Self>, Problem> {
        let Some(value) = machine.read(registry::SETUP, registry::JOURNAL)? else {
            return Ok(None);
        };
        match value.as_text() {
            None => Err(Problem::UnknownJournal(None)),
            Some(text) if text.is_empty() => Ok(None),
            Some(text) => text.parse().map(Some),
        }
    }

    /// Returns when it is on the disk.
    pub fn save(&self, machine: &impl Registry) -> Result<()> {
        machine.create_key(registry::SETUP, Lasting::Always)?;
        let text = Value::from_text(&self.to_string());
        machine.write(registry::SETUP, registry::JOURNAL, &text)?;
        machine.flush(registry::SETUP)
    }

    /// The operation is over. Returns when that is on the disk, with everything before it.
    pub fn clear(machine: &impl Registry) -> Result<()> {
        if machine.read(registry::SETUP, registry::JOURNAL)?.is_none() {
            return Ok(());
        }
        machine.delete(registry::SETUP, registry::JOURNAL)?;
        machine.flush(registry::SETUP)
    }

    pub fn plan(&self) -> Plan {
        match (self.operation, self.step) {
            (Operation::Uninstall, _) => Plan::Uninstall,
            (Operation::Install, _) => Plan::RemoveInstall,
            (Operation::Undo, _) if self.old.is_none() => Plan::RemoveInstall,
            (Operation::Undo, step) => Plan::GoBack(step),
            (Operation::Upgrade, 0..=5) => Plan::GoBack(self.step),
            (Operation::Upgrade, 6..=8) => Plan::Continue,
            (Operation::Upgrade, _) => Plan::Finish,
        }
    }
}

impl fmt::Display for Journal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let operation = OPERATIONS.iter().find(|(one, _)| *one == self.operation);
        let name = operation.map_or("", |(_, name)| name);
        let version = |version: &Option<AppVersion>| {
            version
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default()
        };
        let (old, new) = (version(&self.old), version(&self.new));
        write!(f, "{FORMAT}|{name}|{}|{old}|{new}", self.step)
    }
}

impl FromStr for Journal {
    type Err = Problem;

    /// The error names the highest version in the text, because the setup of that one may
    /// understand it.
    fn from_str(text: &str) -> std::result::Result<Self, Problem> {
        parse(text).ok_or_else(|| Problem::UnknownJournal(highest_version(text)))
    }
}

fn parse(text: &str) -> Option<Journal> {
    let parts: Vec<&str> = text.split('|').collect();
    let &[FORMAT, name, step, old, new] = parts.as_slice() else {
        return None;
    };
    let version = |text: &str| match text {
        "" => Some(None),
        text => text.parse().ok().map(Some),
    };
    let (operation, _) = OPERATIONS.iter().find(|(_, one)| *one == name)?;
    let journal = Journal {
        operation: *operation,
        step: step.parse().ok()?,
        old: version(old)?,
        new: version(new)?,
    };
    let is_complete = match operation {
        Operation::Install => journal.old.is_none() && journal.new.is_some(),
        Operation::Upgrade => journal.old.is_some() && journal.new.is_some(),
        Operation::Undo => journal.new.is_some(),
        Operation::Uninstall => true,
    };
    is_complete.then_some(journal)
}

fn highest_version(text: &str) -> Option<AppVersion> {
    text.split('|')
        .filter_map(|part| part.parse::<AppVersion>().ok())
        .max_by_key(number)
}

/// For a comparison. The text of an [`AppVersion`] is always a version.
pub fn number(version: &AppVersion) -> Option<semver::Version> {
    semver::Version::parse(version.as_str()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::install;
    use tasklumen_ipc::win::testing::FakeRegistry;

    fn version(text: &str) -> Option<AppVersion> {
        Some(AppVersion::new(text).unwrap())
    }

    fn journal(operation: Operation, step: u8, old: &str, new: &str) -> Journal {
        let version = |text: &str| text.parse().ok();
        Journal {
            operation,
            step,
            old: version(old),
            new: version(new),
        }
    }

    #[test]
    fn the_next_run_reads_what_this_one_wrote() {
        let registry = FakeRegistry::new();
        assert_eq!(Journal::read(&registry), Ok(None));
        for (journal, text, plan) in [
            (
                journal(Operation::Upgrade, 5, "1.3.2", "1.4.0"),
                "1|upgrade|5|1.3.2|1.4.0",
                Plan::GoBack(5),
            ),
            (
                journal(Operation::Upgrade, 6, "1.3.2", "1.4.0-beta.1"),
                "1|upgrade|6|1.3.2|1.4.0-beta.1",
                Plan::Continue,
            ),
            (
                journal(Operation::Upgrade, 9, "1.3.2", "1.4.0"),
                "1|upgrade|9|1.3.2|1.4.0",
                Plan::Finish,
            ),
            (
                journal(Operation::Undo, 8, "1.3.2", "1.4.0"),
                "1|undo|8|1.3.2|1.4.0",
                Plan::GoBack(8),
            ),
            (
                journal(Operation::Install, 3, "", "1.4.0"),
                "1|install|3||1.4.0",
                Plan::RemoveInstall,
            ),
            (
                journal(Operation::Undo, 3, "", "1.4.0"),
                "1|undo|3||1.4.0",
                Plan::RemoveInstall,
            ),
            (
                journal(Operation::Uninstall, 4, "1.4.0", ""),
                "1|uninstall|4|1.4.0|",
                Plan::Uninstall,
            ),
        ] {
            assert_eq!(journal.to_string(), text);
            journal.save(&registry).unwrap();
            assert_eq!(Journal::read(&registry), Ok(Some(journal.clone())));
            assert_eq!(journal.plan(), plan, "{text}");
            // The app looks at it too, before it changes the format of its files.
            assert_eq!(install::is_unfinished(&registry), Ok(true));
        }
        Journal::clear(&registry).unwrap();
        assert_eq!(Journal::read(&registry), Ok(None));
        assert_eq!(install::is_unfinished(&registry), Ok(false));
    }

    #[test]
    fn a_journal_of_a_newer_setup_is_left_alone() {
        for (text, highest) in [
            ("2|upgrade|5|1.9.0|1.10.0|x", version("1.10.0")),
            ("1|merge|5|1.3.2|1.4.0", version("1.4.0")),
            ("1|upgrade|5||1.4.0", version("1.4.0")),
            ("1|upgrade|five|1.4.0|1.3.2", version("1.4.0")),
            ("1|upgrade|5|1.4.0|../x", version("1.4.0")),
            ("1|upgrade", None),
            ("?", None),
        ] {
            let unknown = Err(Problem::UnknownJournal(highest));
            assert_eq!(text.parse::<Journal>(), unknown, "{text}");
        }
    }
}
