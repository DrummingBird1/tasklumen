//! The two scheduled tasks, as text. Nothing here asks Windows, so a test can read all of it.

use std::path::Path;
use tasklumen_ipc::hex;
use tasklumen_ipc::names::{PRODUCT, arg, registry, task};
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::replacement::launcher_in_its_folder;
use windows::Win32::Foundation::{ERROR_BAD_PATHNAME, ERROR_INVALID_PARAMETER};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Task {
    pub(super) name: &'static str,
    pub(super) account: Account,
    /// The definition, as the Task Scheduler reads it.
    pub(super) xml: String,
}

/// Whose rights a task has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Account {
    System,
    /// Each user who signs in, with his normal rights.
    Users,
}

impl Account {
    pub(super) const fn sid(self) -> &'static str {
        match self {
            Self::System => "S-1-5-18",
            Self::Users => "S-1-5-32-545",
        }
    }
}

/// Both tasks. The guard accepts a launcher with one of these hashes.
pub(super) fn tasks(system32: &Path, launcher: &Path, hashes: &[[u8; 32]]) -> Result<[Task; 2]> {
    let places = Places {
        system32: usual(system32)?,
        launcher: usual(launcher)?,
        options: &format!(r"HKLM\{}", registry::TASK_MANAGER_OPTIONS),
        rules: &format!(r"HKLM\{}", registry::APPLOCKER_EXE),
    };
    if !(1..=2).contains(&hashes.len()) {
        let what = "guard the launcher without its hash";
        return Err(WinError::new(what, ERROR_INVALID_PARAMETER));
    }
    Ok([guard(&places, hashes), check(places.launcher)])
}

/// Where the guard looks. A test has other places.
struct Places<'a> {
    system32: &'a str,
    launcher: &'a str,
    /// The key with our value, with its root.
    options: &'a str,
    /// The rules of AppLocker for programs, with the root.
    rules: &'a str,
}

/// `cmd.exe` takes every letter between quotes as it is, except `%`. Others than these depend on the
/// language of Windows.
fn usual(path: &Path) -> Result<&str> {
    let usual = |byte| (b' '..=b'~').contains(&byte) && byte != b'%' && byte != b'"';
    path.to_str()
        .filter(|path| path.bytes().all(usual))
        .ok_or(WinError::new("guard this path", ERROR_BAD_PATHNAME))
}

/// Consists of programs of Windows only, so it works when all our files are gone. The one thing that
/// it can do is to delete our value.
fn guard(places: &Places, hashes: &[[u8; 32]]) -> Task {
    let triggers = "\
    <BootTrigger><Enabled>true</Enabled></BootTrigger>
    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>
    <SessionStateChangeTrigger>
      <Enabled>true</Enabled>
      <StateChange>SessionUnlock</StateChange>
    </SessionStateChangeTrigger>
    <TimeTrigger>
      <Repetition><Interval>PT1H</Interval></Repetition>
      <StartBoundary>2000-01-01T00:00:00</StartBoundary>
      <Enabled>true</Enabled>
    </TimeTrigger>";
    let settings = "\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT5M</ExecutionTimeLimit>";
    define(&Definition {
        name: task::GUARD,
        description: "Lets Windows open its own Task Manager again when the launcher of Tasklumen \
                      is missing, changed or blocked.",
        triggers,
        account: Account::System,
        settings,
        program: &format!(r"{}\cmd.exe", places.system32),
        arguments: &command(places, hashes),
    })
}

/// The guard cannot see a rule that blocks only users. This sees it, and the app reads the result.
fn check(launcher: &str) -> Task {
    let settings = "\
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT1M</ExecutionTimeLimit>";
    define(&Definition {
        name: task::CHECK,
        description: "Checks that the launcher of Tasklumen can run for the user who signs in. It \
                      opens and changes nothing.",
        triggers: "    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>",
        account: Account::Users,
        settings,
        program: launcher,
        arguments: arg::SELF_CHECK,
    })
}

/// What `cmd.exe` gets. It deletes our value
///
/// 1. if the launcher is missing, or if it has the wrong hash three times, with a pause in between.
///    Any user can keep a file from being read for a moment.
/// 2. if there are rules for programs. They may block users, and SYSTEM does not notice that.
/// 3. if the launcher does not run.
///
/// The hash comes before the start, because `cmd.exe` waits for ever for an empty program.
fn command(places: &Places, hashes: &[[u8; 32]]) -> String {
    let Places {
        system32,
        launcher,
        options,
        rules,
    } = places;
    let tool = |name: &str| format!(r#""{system32}\{name}.exe""#);
    let [certutil, find, findstr, ping, reg] =
        ["certutil", "find", "findstr", "ping", "reg"].map(tool);
    let hashes: Vec<String> = hashes.iter().map(|hash| hex::encode(hash)).collect();
    let hashes = hashes.join(" ");
    let debugger = registry::DEBUGGER;
    let end = launcher_in_its_folder();

    let intact = format!(
        r#"{certutil} -hashfile "{launcher}" SHA256 2>nul | {findstr} /i /x "{hashes}" >nul"#
    );
    // `timeout.exe` ends at once if there is no console.
    let wait = format!("{ping} -n 4 127.0.0.1 >nul");
    let ours =
        format!(r#"{reg} query "{options}" /v {debugger} /reg:64 2>nul | {find} /i "{end}" >nul"#);
    let remove = format!(r#"{reg} delete "{options}" /v {debugger} /f /reg:64"#);
    let rules = format!(r#"{reg} query "{rules}" /f * /k /reg:64 >nul 2>&1"#);
    let check = arg::SELF_CHECK;

    let give_up = format!("({ours} && {remove})");
    let again = format!("({wait} & {intact})");
    let command = [
        format!(r#"(if not exist "{launcher}" {give_up})"#),
        format!("{intact} || {again} || {again} || {give_up}"),
        format!("{rules} && {give_up}"),
        format!(r#"{intact} && ("{launcher}" {check} >nul 2>&1 || {give_up})"#),
    ];
    format!(r#"/d /v:off /s /c "{}""#, command.join(" & "))
}

struct Definition<'a> {
    name: &'static str,
    description: &'a str,
    triggers: &'a str,
    account: Account,
    settings: &'a str,
    program: &'a str,
    arguments: &'a str,
}

fn define(task: &Definition) -> Task {
    let sid = task.account.sid();
    let principal = match task.account {
        Account::System => {
            format!("<UserId>{sid}</UserId><RunLevel>HighestAvailable</RunLevel>")
        }
        Account::Users => {
            format!("<GroupId>{sid}</GroupId><RunLevel>LeastPrivilege</RunLevel>")
        }
    };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>{PRODUCT}</Author>
    <Description>{}</Description>
    <URI>{}\{}</URI>
  </RegistrationInfo>
  <Triggers>
{}
  </Triggers>
  <Principals>
    <Principal id="Author">{principal}</Principal>
  </Principals>
  <Settings>
{}
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>{}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        escape(task.description),
        task::FOLDER,
        task.name,
        task.triggers,
        task.settings,
        escape(task.program),
        escape(task.arguments),
    );
    Task {
        name: task.name,
        account: task.account,
        xml,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Whether a registered task does what it is meant to do. Windows may have added settings, but it
/// must not have left one out or changed it. Both must be as the Task Scheduler writes them.
pub(super) fn is_as_meant(registered: &str, meant: &str) -> bool {
    // First comes who has written the task, and when. That does not matter.
    fn elements(xml: &str) -> impl Iterator<Item = &str> {
        let (_, xml) = xml.split_once("</RegistrationInfo>").unwrap_or_default();
        let parts = xml.split('<').map(str::trim);
        parts.filter(|part| !part.is_empty() && !part.starts_with('/'))
    }
    let mut found = elements(registered);
    let mut meant = elements(meant).peekable();
    meant.peek().is_some() && meant.all(|element| found.any(|one| one == element))
}

#[cfg(test)]
mod tests;
