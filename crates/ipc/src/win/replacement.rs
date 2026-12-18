//! Which program Windows starts when somebody asks for its Task Manager, and whether that can be
//! Tasklumen.
//!
//! Only setup changes it. Everybody else reads it here, so that all programs mean the same.

use super::error::Result;
use super::file::sha256_of;
use super::install::Install;
use super::registry::{Registry, Value};
use crate::names::{arg, file, registry};
use std::path::Path;
use windows::Win32::System::Registry::{REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ, REG_VALUE_TYPE};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CLEANBOOT};

/// Whether the app and setup offer it to the user. Every build does, also one without a code
/// signature (the owner's decision of 2026-12-17): off until the user turns it on, only in an
/// installed copy and only in the settings, after Ctrl+Alt+Esc, and with the warning that security
/// programs may block an unsigned launcher at any later time. A portable copy never offers it.
/// [`arg::REPLACE`] works in every build.
pub const IS_OFFERED: bool = true;

/// What the registry says now. That is the truth, and not what setup remembers about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replacement {
    /// Nothing: Windows starts its own Task Manager.
    None,
    /// Our launcher, in whatever way it is written.
    Ours,
    /// Another tool. Also a value that nobody understands.
    Other(Value),
}

impl Replacement {
    pub fn of(machine: &impl Registry) -> Result<Self> {
        let value = machine.read(registry::TASK_MANAGER_OPTIONS, registry::DEBUGGER)?;
        Ok(match value {
            None => Self::None,
            Some(value) if names_our_launcher(&value) => Self::Ours,
            Some(value) => Self::Other(value),
        })
    }
}

/// The same test that the guard task makes with `find.exe`. If the two differed, a value could
/// exist that nobody removes.
fn names_our_launcher(value: &Value) -> bool {
    let is_text = matches!(
        REG_VALUE_TYPE(value.kind),
        REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ
    );
    let (pairs, _) = value.data.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16_lossy(&units).to_ascii_lowercase();
    is_text && text.contains(&launcher_in_its_folder().to_ascii_lowercase())
}

/// What the guard task looks for: the end of the path of our launcher.
pub fn launcher_in_its_folder() -> String {
    format!(r"\{}\{}", crate::names::PRODUCT, file::LAUNCHER)
}

/// The value that makes Windows start our launcher.
pub fn ours(install: &Install) -> Value {
    let launcher = install.launcher();
    Value::from_text(&format!("\"{}\" {}", launcher.display(), arg::IFEO))
}

/// What the user can type in a terminal opened as administrator if nothing else helps. Windows
/// starts its own Task Manager again after that.
pub fn repair_line() -> String {
    let key = registry::TASK_MANAGER_OPTIONS;
    format!(r#"reg delete "HKLM\{key}" /v {} /f"#, registry::DEBUGGER)
}

/// Says which value of another tool the user agreed to replace: see [`arg::INSTEAD_OF`]. Setup
/// compares it, because the value may have changed since the question.
pub fn fingerprint(value: &Value) -> Result<[u8; 32]> {
    let mut bytes = value.kind.to_le_bytes().to_vec();
    bytes.extend_from_slice(&value.data);
    sha256_of(&bytes)
}

/// Why Tasklumen cannot stand in for Windows Task Manager on this PC, or must not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Obstacle {
    SafeMode,
    /// The guard task could not handle the path of the launcher.
    UnusualPath,
    /// Another tool uses options of Windows that depend on the path of a program.
    PathFilter,
    /// See [`is_forbidden`].
    Policy,
    /// The administrator has rules for programs. They could block the launcher at any time.
    AppLocker,
    /// Another tool stands in already, and the user has not agreed to give up this value. This is
    /// the only obstacle that a question can remove, so it is the last one to be looked for.
    OtherTool(Value),
}

/// The first obstacle. A normal user can see all of them, so the app and setup look before they
/// ask for an administrator, and setup looks once more when it has the rights.
///
/// `user` has the settings of the one who is signed in. `agreed` is the [`fingerprint`] of the
/// value that he wants to give up.
pub fn obstacle(
    machine: &impl Registry,
    user: &impl Registry,
    install: &Install,
    safe_mode: bool,
    agreed: Option<[u8; 32]>,
) -> Result<Option<Obstacle>> {
    let filter = machine.read(registry::TASK_MANAGER_OPTIONS, registry::USE_FILTER)?;
    Ok(Some(if safe_mode {
        Obstacle::SafeMode
    } else if !is_usual(&install.launcher()) {
        Obstacle::UnusualPath
    } else if filter.is_some_and(is_set) {
        Obstacle::PathFilter
    } else if is_forbidden(user)? {
        Obstacle::Policy
    } else if !machine.keys(registry::APPLOCKER_EXE)?.is_empty() {
        Obstacle::AppLocker
    } else if let Replacement::Other(value) = Replacement::of(machine)?
        && agreed != Some(fingerprint(&value)?)
    {
        Obstacle::OtherTool(value)
    } else {
        return Ok(None);
    }))
}

/// Whether the administrator does not allow this user to open a task manager. Windows' own one
/// then says so.
pub fn is_forbidden(user: &impl Registry) -> Result<bool> {
    let value = user.read(registry::POLICIES, registry::DISABLE_TASK_MANAGER)?;
    Ok(value.is_some_and(is_set))
}

/// Whether Windows has started with only what it needs.
pub fn safe_mode() -> bool {
    // SAFETY: the call has no conditions.
    unsafe { GetSystemMetrics(SM_CLEANBOOT) != 0 }
}

/// A value of an unexpected kind counts, because nobody knows how Windows takes it.
fn is_set(value: Value) -> bool {
    value.as_number() != Some(0)
}

/// `cmd.exe` expands what stands between two `%`, and other letters than these depend on the
/// language of Windows.
fn is_usual(path: &Path) -> bool {
    let usual = |byte| (b' '..=b'~').contains(&byte) && byte != b'%';
    path.to_str().is_some_and(|path| path.bytes().all(usual))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::registry::Lasting;
    use crate::win::testing::FakeRegistry;
    use std::path::PathBuf;

    fn found(value: &Value) -> Replacement {
        let machine = FakeRegistry::new();
        let key = registry::TASK_MANAGER_OPTIONS;
        machine.create_key(key, Lasting::Always).unwrap();
        machine.write(key, registry::DEBUGGER, value).unwrap();
        Replacement::of(&machine).unwrap()
    }

    #[test]
    fn our_launcher_is_recognised_however_it_is_written() {
        let install = Install::at(PathBuf::from(r"C:\Program Files\Tasklumen"));
        let value = ours(&install);
        let expected = r#""C:\Program Files\Tasklumen\tasklumen-launcher.exe" --ifeo"#;
        assert_eq!(value.as_text().as_deref(), Some(expected));
        assert_eq!(found(&value), Replacement::Ours);
        for text in [
            r"%ProgramFiles%\TASKLUMEN\Tasklumen-Launcher.EXE",
            r#""D:\Apps\Tasklumen\tasklumen-launcher.exe" --ifeo --new"#,
        ] {
            let mut value = Value::from_text(text);
            for kind in [REG_SZ, REG_EXPAND_SZ, REG_MULTI_SZ] {
                value.kind = kind.0;
                assert_eq!(found(&value), Replacement::Ours, "{value:?}");
            }
        }
    }

    #[test]
    fn everything_else_belongs_to_another_tool() {
        assert_eq!(Replacement::of(&FakeRegistry::new()), Ok(Replacement::None));
        let mut odd = Value::from_text(r"C:\a\procexp64.exe");
        odd.data.push(7);
        for value in [
            Value::from_text(r#""C:\tools\procexp64.exe""#),
            Value::from_text(r"C:\Tasklumen\other\tasklumen-launcher.exe"),
            Value::from_text(""),
            Value::from_number(1),
            Value::from_bytes(&ours(&Install::at(PathBuf::from(r"C:\Tasklumen"))).data),
            odd,
        ] {
            assert_eq!(found(&value), Replacement::Other(value));
        }
    }

    #[test]
    fn every_obstacle_is_found() {
        let install = Install::at(PathBuf::from(r"C:\Program Files\Tasklumen"));
        let tool = Value::from_text(r"C:\tools\procexp64.exe");
        let options = registry::TASK_MANAGER_OPTIONS;
        let with = |key: &str, name: &str, value: &Value| {
            let machine = FakeRegistry::new();
            machine.create_key(key, Lasting::Always).unwrap();
            machine.write(key, name, value).unwrap();
            machine
        };
        let clean = FakeRegistry::new();
        let look = |machine: &FakeRegistry, user: &FakeRegistry, agreed| {
            obstacle(machine, user, &install, false, agreed).unwrap()
        };
        assert_eq!(look(&clean, &clean, None), None);
        let ours = with(options, registry::DEBUGGER, &ours(&install));
        assert_eq!(look(&ours, &clean, None), None);

        let safe_mode = obstacle(&clean, &clean, &install, true, None);
        assert_eq!(safe_mode, Ok(Some(Obstacle::SafeMode)));
        for folder in [r"C:\100%\Tasklumen", r"C:\Programme für alle\Tasklumen"] {
            let install = Install::at(PathBuf::from(folder));
            let unusual = obstacle(&clean, &clean, &install, false, None);
            assert_eq!(unusual, Ok(Some(Obstacle::UnusualPath)), "{folder}");
        }
        for (value, filter, policy) in [
            (Value::from_number(0), None, None),
            (
                Value::from_number(1),
                Some(Obstacle::PathFilter),
                Some(Obstacle::Policy),
            ),
            (
                Value::from_text("0"),
                Some(Obstacle::PathFilter),
                Some(Obstacle::Policy),
            ),
        ] {
            let machine = with(options, registry::USE_FILTER, &value);
            assert_eq!(look(&machine, &clean, None), filter, "{value:?}");
            let user = with(registry::POLICIES, registry::DISABLE_TASK_MANAGER, &value);
            assert_eq!(look(&clean, &user, None), policy, "{value:?}");
            // The settings of the PC and those of the user are not mixed up.
            assert_eq!(look(&user, &machine, None), None);
        }
        let rules = FakeRegistry::new();
        rules
            .create_key(registry::APPLOCKER_EXE, Lasting::Always)
            .unwrap();
        assert_eq!(look(&rules, &clean, None), None);
        let rule = format!(r"{}\a9e18c21", registry::APPLOCKER_EXE);
        rules.create_key(&rule, Lasting::Always).unwrap();
        assert_eq!(look(&rules, &clean, None), Some(Obstacle::AppLocker));

        let other = with(options, registry::DEBUGGER, &tool);
        let agreed = fingerprint(&tool).unwrap();
        let in_the_way = Some(Obstacle::OtherTool(tool));
        assert_eq!(look(&other, &clean, None), in_the_way);
        assert_eq!(look(&other, &clean, Some([0; 32])), in_the_way);
        assert_eq!(look(&other, &clean, Some(agreed)), None);
    }

    /// It is in the help pages too.
    #[test]
    fn the_repair_line_stays_as_it_is() {
        let expected = concat!(
            r#"reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\"#,
            r#"Image File Execution Options\taskmgr.exe" /v Debugger /f"#
        );
        assert_eq!(repair_line(), expected);
    }

    #[test]
    fn an_agreement_is_good_for_one_value_only() {
        let value = Value::from_text(r"C:\tools\procexp64.exe");
        let agreed = fingerprint(&value).unwrap();
        assert_eq!(fingerprint(&value.clone()), Ok(agreed));
        let mut other_kind = value.clone();
        other_kind.kind = REG_EXPAND_SZ.0;
        for other in [other_kind, Value::from_text(r"C:\tools\procexp65.exe")] {
            assert_ne!(fingerprint(&other), Ok(agreed));
        }
    }
}
