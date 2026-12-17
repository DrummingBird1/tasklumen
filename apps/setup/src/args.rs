//! What the command line asks for.
//!
//! Any program can start setup with any words, and Windows then asks for an administrator. So a
//! command that nobody knows is refused. An option that nobody knows is ignored: it may come from a
//! version that is newer than this one.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use tasklumen_ipc::hex;
use tasklumen_ipc::names::arg;

/// The user wants Tasklumen to look for a new version once a day. The half of setup that shows the
/// page says so to the half that has administrator rights.
pub const UPDATE_CHECK: &str = "--update-check";

/// He does not. Scripts and winget can say this too. Without either word the app asks.
pub const NO_UPDATE_CHECK: &str = "--no-update-check";

/// Another start of this program has asked Windows for an administrator and got this one. With UAC
/// off Windows asks nobody and starts it with the rights of the user. Without this word that one
/// would ask again, and so on for ever.
pub const AS_ADMINISTRATOR: &str = "--as-administrator";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arguments {
    pub command: Command,
    /// [`arg::SILENT`]: no window and no question.
    pub is_silent: bool,
    /// [`AS_ADMINISTRATOR`]
    pub has_asked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// [`arg::SELF_CHECK`]
    SelfCheck,
    /// No command: this program is the download.
    Install(Choice),
    /// [`arg::APPLY`]
    Apply {
        package: PathBuf,
        allow_downgrade: bool,
    },
    /// [`arg::REGISTER`]
    Register,
    /// [`arg::REPAIR`]
    Repair,
    /// [`arg::REMOVE`]
    Uninstall,
    /// [`arg::REPLACE`] with [`arg::ON`]. The hash says which other tool the user gives up.
    ReplaceOn(Option<[u8; 32]>),
    /// [`arg::REPLACE`] with [`arg::OFF`]
    ReplaceOff,
}

/// The answers to the questions of the page. `None`: not answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub scope: Option<Scope>,
    pub update_check: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// [`arg::MACHINE`]: in Program Files, for everybody who uses this PC.
    Machine,
    /// [`arg::USER`]: in the folder of the user, without administrator rights.
    User,
}

/// The words make no sense, so setup does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misuse {
    UnknownCommand,
    /// The word that should come after this one is missing.
    Incomplete(&'static str),
    NotAHash,
    OnOrOff,
    MachineOrUser,
    /// In silent mode nobody can be asked.
    ForWhom,
}

impl fmt::Display for Misuse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCommand => f.write_str("unknown command"),
            Self::Incomplete(word) => write!(f, "something is missing after {word}"),
            Self::NotAHash => write!(f, "what follows {} is not a hash", arg::INSTEAD_OF),
            Self::OnOrOff => write!(f, "{} needs {} or {}", arg::REPLACE, arg::ON, arg::OFF),
            Self::MachineOrUser => {
                write!(f, "either {} or {}, not both", arg::MACHINE, arg::USER)
            }
            Self::ForWhom => {
                write!(f, "{} needs {} or {}", arg::SILENT, arg::MACHINE, arg::USER)
            }
        }
    }
}

impl std::error::Error for Misuse {}

impl Arguments {
    /// `words` are those after the name of the program.
    pub fn parse(words: impl IntoIterator<Item = OsString>) -> Result<Self, Misuse> {
        let words: Vec<OsString> = words.into_iter().collect();
        let has = |word: &str| words.iter().any(|found| found == word);
        let after = |word: &'static str| {
            let place = words.iter().position(|found| found == word)?;
            Some(
                words
                    .get(place.saturating_add(1))
                    .ok_or(Misuse::Incomplete(word)),
            )
        };
        let instead_of = || {
            let Some(hash) = after(arg::INSTEAD_OF).transpose()? else {
                return Ok(None);
            };
            let hash = hash.to_str().and_then(hex::decode).ok_or(Misuse::NotAHash);
            hash.map(Some)
        };
        let command = words.first().and_then(|word| word.to_str());
        let command = match command {
            _ if has(arg::SELF_CHECK) => Command::SelfCheck,
            Some(arg::APPLY) => Command::Apply {
                package: after(arg::PACKAGE)
                    .ok_or(Misuse::Incomplete(arg::APPLY))??
                    .into(),
                allow_downgrade: has(arg::ALLOW_DOWNGRADE),
            },
            Some(arg::REGISTER) => Command::Register,
            Some(arg::REPAIR) => Command::Repair,
            Some(arg::REMOVE) => Command::Uninstall,
            Some(arg::REPLACE) => match (has(arg::ON), has(arg::OFF)) {
                (true, false) => Command::ReplaceOn(instead_of()?),
                (false, true) => Command::ReplaceOff,
                _ => return Err(Misuse::OnOrOff),
            },
            Some(word) if !word.starts_with("--") => return Err(Misuse::UnknownCommand),
            None if !words.is_empty() => return Err(Misuse::UnknownCommand),
            _ => Command::Install(Choice {
                scope: match (has(arg::MACHINE), has(arg::USER)) {
                    (true, true) => return Err(Misuse::MachineOrUser),
                    (true, false) => Some(Scope::Machine),
                    (false, true) => Some(Scope::User),
                    (false, false) if has(arg::SILENT) => return Err(Misuse::ForWhom),
                    (false, false) => None,
                },
                // Whoever says both words wants to be left alone.
                update_check: if has(NO_UPDATE_CHECK) {
                    Some(false)
                } else {
                    has(UPDATE_CHECK).then_some(true)
                },
            }),
        };
        Ok(Self {
            command,
            is_silent: has(arg::SILENT),
            has_asked: has(AS_ADMINISTRATOR),
        })
    }
}

impl Choice {
    /// The words that bring these answers to another start of this program.
    pub fn words(self) -> Vec<&'static str> {
        let scope = self.scope.map(|scope| match scope {
            Scope::Machine => arg::MACHINE,
            Scope::User => arg::USER,
        });
        let update_check = self.update_check.map(|answer| match answer {
            true => UPDATE_CHECK,
            false => NO_UPDATE_CHECK,
        });
        scope.into_iter().chain(update_check).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    fn parse(line: &str) -> Result<Arguments, Misuse> {
        Arguments::parse(line.split_whitespace().map(OsString::from))
    }

    fn command(line: &str) -> Command {
        parse(line).unwrap().command
    }

    /// Other programs, winget and entries in the registry contain these lines.
    #[test]
    fn the_lines_of_other_programs_work() {
        let hash = "0f".repeat(32);
        assert_eq!(command("--selfcheck"), Command::SelfCheck);
        assert_eq!(command("register"), Command::Register);
        assert_eq!(command("repair"), Command::Repair);
        assert_eq!(command("replace --off"), Command::ReplaceOff);
        assert_eq!(command("replace --on"), Command::ReplaceOn(None));
        assert_eq!(
            command(&format!("replace --on --instead-of {hash}")),
            Command::ReplaceOn(Some([15; 32]))
        );
        assert_eq!(
            command(r"apply --package C:\a.pkg"),
            Command::Apply {
                package: r"C:\a.pkg".into(),
                allow_downgrade: false
            }
        );
        let silent = parse("uninstall --silent").unwrap();
        assert!(silent.is_silent && silent.command == Command::Uninstall);

        let silent = parse("--silent --machine --no-update-check").unwrap();
        let choice = Choice {
            scope: Some(Scope::Machine),
            update_check: Some(false),
        };
        assert!(silent.is_silent && silent.command == Command::Install(choice));
        assert_eq!(command(""), Command::Install(Choice::default()));
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        for (line, misuse) in [
            ("uninstal", Misuse::UnknownCommand),
            ("replace", Misuse::OnOrOff),
            ("replace --on --off", Misuse::OnOrOff),
            (
                "replace --on --instead-of",
                Misuse::Incomplete("--instead-of"),
            ),
            ("replace --on --instead-of 0f", Misuse::NotAHash),
            ("apply", Misuse::Incomplete("apply")),
            ("apply --package", Misuse::Incomplete("--package")),
            ("--machine --user", Misuse::MachineOrUser),
            ("--silent", Misuse::ForWhom),
        ] {
            assert_eq!(parse(line), Err(misuse), "{line}");
        }
        let no_text = Arguments::parse([OsString::from_wide(&[0xD800])]);
        assert_eq!(no_text, Err(Misuse::UnknownCommand));
        // An option of a newer version.
        assert_eq!(command("repair --gently"), Command::Repair);
    }

    #[test]
    fn the_answers_of_the_page_reach_the_other_half() {
        for scope in [None, Some(Scope::Machine), Some(Scope::User)] {
            for update_check in [None, Some(true), Some(false)] {
                let choice = Choice {
                    scope,
                    update_check,
                };
                let line = choice.words().join(" ");
                assert_eq!(command(&line), Command::Install(choice));
            }
        }
    }
}
