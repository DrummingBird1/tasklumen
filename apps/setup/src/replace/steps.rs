//! The steps that turn the replacement on and off.
//!
//! The power can go between any two of them. So a note is on the disk before the change that it is
//! about, and an interrupted run is never continued: the way back begins again from its beginning.

use super::{Now, OffError, OnError, Reason};
use std::path::PathBuf;
use tasklumen_ipc::names::registry::{
    DEBUGGER, KEY_CREATED, OURS, PREV_DATA, PREV_KIND, PREV_TYPE, REPLACEMENT, STATE,
    TASK_MANAGER_OPTIONS,
};
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::file;
use tasklumen_ipc::win::install::{Install, is_unfinished};
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_ipc::win::replacement::{Obstacle, Replacement, fingerprint, ours};
use windows::Win32::Foundation::{ERROR_BUSY, ERROR_INVALID_FUNCTION, ERROR_NOT_FOUND};

/// What the steps need from the PC.
pub(super) trait Pc {
    type Machine: Registry;

    /// The settings of the PC as 64-bit programs see them, and as 32-bit programs do. For our
    /// values Windows keeps only one copy, so both should always say the same.
    fn views(&self) -> [&Self::Machine; 2];
    fn install(&self) -> &Install;

    /// See [`tasklumen_ipc::win::replacement::obstacle`].
    fn obstacle(&self, agreed: Option<[u8; 32]>) -> Result<Option<Obstacle>>;
    /// The launcher starts, looks at itself and ends.
    fn self_check(&self, who: Who) -> Result<()>;
    /// Asks Windows for its Task Manager. An error if anything else comes than our launcher, or if
    /// that one would not open Tasklumen.
    fn live_test(&self, who: Who) -> Result<()>;
    /// What Windows starts if somebody asks for its Task Manager. It does not run.
    fn what_starts(&self) -> Result<Started>;
    /// See [`super::previous::is_gone`].
    fn is_gone(&self, value: &Value) -> bool;

    /// Registers both tasks, reads them back, and removes all others in our folder.
    fn register_tasks(&self, launchers: &[[u8; 32]]) -> Result<()>;
    /// No error if there are none.
    fn remove_tasks(&self) -> Result<()>;
    /// Returns when the guard has ended. An error if it has found something wrong.
    fn run_guard(&self) -> Result<()>;
}

/// Whose rights a program has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Who {
    Administrator,
    /// The one who is signed in.
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Started {
    TaskManager,
    Launcher,
    Other(PathBuf),
}

/// What setup remembers about itself. What really happens depends on [`DEBUGGER`] alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off = 0,
    TurningOn = 1,
    On = 2,
    TurningOff = 3,
}

impl State {
    fn read(machine: &impl Registry) -> Result<Self> {
        let Some(value) = machine.read(REPLACEMENT, STATE)? else {
            return Ok(Self::Off);
        };
        Ok(match value.as_number() {
            Some(0) => Self::Off,
            Some(1) => Self::TurningOn,
            Some(2) => Self::On,
            // Also if nobody understands it. The way back is right from everywhere.
            _ => Self::TurningOff,
        })
    }

    fn write(self, machine: &impl Registry) -> Result<()> {
        machine.create_key(REPLACEMENT, Lasting::Always)?;
        machine.write(REPLACEMENT, STATE, &Value::from_number(self as u32))?;
        machine.flush(REPLACEMENT)
    }
}

/// What was there before us, and what we put in its place.
struct Backup {
    previous: Option<Value>,
    key_created: bool,
    ours: Option<Value>,
}

impl Backup {
    /// Looks at what is there now.
    fn take(pc: &impl Pc) -> Result<Self> {
        let [machine, _] = pc.views();
        let (above, name) = TASK_MANAGER_OPTIONS.rsplit_once('\\').unwrap_or_default();
        let keys = machine.keys(above)?;
        Ok(Self {
            previous: machine.read(TASK_MANAGER_OPTIONS, DEBUGGER)?,
            key_created: !keys.iter().any(|key| key.eq_ignore_ascii_case(name)),
            ours: Some(ours(pc.install())),
        })
    }

    /// It counts only when a [`State`] other than off follows.
    fn save(&self, machine: &impl Registry) -> Result<()> {
        let mut values = vec![
            (
                PREV_KIND,
                Value::from_number(self.previous.is_some().into()),
            ),
            (KEY_CREATED, Value::from_number(self.key_created.into())),
        ];
        if let Some(previous) = &self.previous {
            values.push((PREV_TYPE, Value::from_number(previous.kind)));
            values.push((PREV_DATA, Value::from_bytes(&previous.data)));
        }
        values.extend(self.ours.clone().map(|ours| (OURS, ours)));
        machine.create_key(REPLACEMENT, Lasting::Always)?;
        for (name, value) in &values {
            machine.write(REPLACEMENT, name, value)?;
        }
        machine.flush(REPLACEMENT)
    }

    /// Something that is missing or damaged counts as nothing: what nobody knows cannot be put
    /// back.
    fn read(machine: &impl Registry) -> Result<Self> {
        let read = |name| machine.read(REPLACEMENT, name);
        let number = |name| read(name).map(|value| value?.as_number());
        let data = read(PREV_DATA)?.and_then(|value| value.as_bytes().map(<[u8]>::to_vec));
        let previous = match (number(PREV_KIND)?, number(PREV_TYPE)?, data) {
            (Some(1), Some(kind), Some(data)) => Some(Value { kind, data }),
            _ => None,
        };
        Ok(Self {
            previous,
            key_created: number(KEY_CREATED)? == Some(1),
            ours: read(OURS)?,
        })
    }

    fn forget(machine: &impl Registry) -> Result<()> {
        // Without the first one the others mean nothing.
        for name in [PREV_KIND, PREV_TYPE, PREV_DATA, KEY_CREATED, OURS] {
            machine.delete(REPLACEMENT, name)?;
        }
        Ok(())
    }
}

/// See [`super::on`].
pub(super) fn on(pc: &impl Pc, instead_of: Option<[u8; 32]>) -> std::result::Result<(), OnError> {
    check(pc, instead_of)?;
    let [machine, _] = pc.views();
    let mut agreed = instead_of;
    // Our own value must never be taken for that of another tool.
    if State::read(machine)? != State::Off || Replacement::of(machine)? == Replacement::Ours {
        match off(pc) {
            // The user has given up that tool when he turned this on before.
            Ok(Now::Previous(value)) => agreed = Some(fingerprint(&value)?),
            Ok(_) => {}
            Err(way_back) => return Err(OnError::NotUndone(reason(&way_back), way_back)),
        }
    }

    let backup = Backup::take(pc)?;
    if let Some(value) = &backup.previous
        && agreed != Some(fingerprint(value)?)
    {
        let tool = Obstacle::OtherTool(value.clone());
        return Err(OnError::Refused(Reason::Obstacle(tool)));
    }
    let launcher = file::open_to_read(&pc.install().launcher())?;
    let hash = file::sha256(&launcher)?;
    drop(launcher);
    if let Err(error) = backup.save(machine) {
        // It does not count, and nothing else has changed.
        let _ = Backup::forget(machine);
        return Err(error.into());
    }
    take_the_place(pc, &backup, hash).map_err(|error| match off(pc) {
        Ok(_) => OnError::Undone(error),
        Err(way_back) => OnError::NotUndone(error, way_back),
    })
}

/// Everything that can be known before anything is changed.
fn check(pc: &impl Pc, agreed: Option<[u8; 32]>) -> std::result::Result<(), OnError> {
    let refused = |reason| Err(OnError::Refused(reason));
    let [machine, _] = pc.views();
    let launcher = file::open_to_look(&pc.install().launcher());
    let has_launcher = launcher.is_ok_and(|launcher| file::is_plain(&launcher) == Ok(true));
    if !has_launcher || pc.install().in_use(machine)?.is_none() {
        return refused(Reason::NotInstalled);
    }
    if is_unfinished(machine)? {
        return refused(Reason::UnfinishedSetup);
    }
    if let Some(obstacle) = pc.obstacle(agreed)? {
        return refused(Reason::Obstacle(obstacle));
    }
    if let Err(error) = pc.self_check(Who::Administrator) {
        return refused(Reason::BlockedElevated(error));
    }
    if let Err(error) = pc.self_check(Who::User) {
        return refused(Reason::BlockedForUser(error));
    }
    Ok(())
}

/// After an error the way back begins.
fn take_the_place(pc: &impl Pc, backup: &Backup, launcher: [u8; 32]) -> Result<()> {
    let [machine, _] = pc.views();
    State::TurningOn.write(machine)?;
    // First the guard, then what it guards.
    pc.register_tasks(&[launcher])?;
    if machine.read(TASK_MANAGER_OPTIONS, DEBUGGER)? != backup.previous {
        return Err(somebody_else());
    }
    put(pc, backup.ours.as_ref())?;
    pc.live_test(Who::Administrator)?;
    pc.live_test(Who::User)?;
    pc.run_guard()?;
    if Replacement::of(machine)? != Replacement::Ours {
        let what = "let the guard task find a healthy launcher";
        return Err(WinError::new(what, ERROR_NOT_FOUND));
    }
    State::On.write(machine)
}

fn somebody_else() -> WinError {
    let what = "change what Windows opens, while another program changes it too";
    WinError::new(what, ERROR_BUSY)
}

/// Makes this the value, or deletes it, and reads it back. Then it is on the disk.
fn put(pc: &impl Pc, value: Option<&Value>) -> Result<()> {
    let key = TASK_MANAGER_OPTIONS;
    for view in pc.views() {
        if view.read(key, DEBUGGER)?.as_ref() == value {
            continue;
        }
        if let Some(value) = value {
            view.create_key(key, Lasting::Always)?;
            view.write(key, DEBUGGER, value)?;
        } else {
            view.delete(key, DEBUGGER)?;
        }
    }
    let [machine, _] = pc.views();
    // Windows saves all settings of the PC together, and this key always exists.
    machine.flush(REPLACEMENT)?;
    for view in pc.views() {
        if view.read(key, DEBUGGER)?.as_ref() != value {
            return Err(somebody_else());
        }
    }
    Ok(())
}

/// See [`super::off`].
pub(super) fn off(pc: &impl Pc) -> std::result::Result<Now, OffError> {
    let [machine, _] = pc.views();
    if State::read(machine)? == State::Off {
        let now = match Replacement::of(machine)? {
            // Somebody has deleted the note. The backup may still be there.
            Replacement::Ours => None,
            Replacement::None => Some(Now::TaskManager),
            Replacement::Other(value) => Some(Now::OtherTool(value)),
        };
        if let Some(now) = now {
            // If there is a backup, that run has not come far enough to need it.
            Backup::forget(machine)?;
            let _ = pc.remove_tasks();
            return Ok(now);
        }
    }

    State::TurningOff.write(machine)?;
    let backup = Backup::read(machine)?;
    // Another tool may change the value at this moment. Then the second look finds that out.
    let now = give_back(pc, &backup).or_else(|_| give_back(pc, &backup))?;
    if backup.key_created {
        machine.delete_empty_key(TASK_MANAGER_OPTIONS)?;
        machine.flush(REPLACEMENT)?;
    }
    let now = look(pc, now)?;
    // Without our value they have nothing more to do.
    let _ = pc.remove_tasks();
    Backup::forget(machine)?;
    State::Off.write(machine)?;
    Ok(now)
}

/// Puts back what was there before us, unless another tool has taken our place.
fn give_back(pc: &impl Pc, backup: &Backup) -> Result<Now> {
    let [machine, _] = pc.views();
    let now = match Replacement::of(machine)? {
        Replacement::Other(value) if backup.ours.as_ref() != Some(&value) => {
            // If it is the one from before us, that tool has done our work.
            if backup.previous.as_ref() == Some(&value) {
                Now::Previous(value)
            } else {
                Now::OtherTool(value)
            }
        }
        // Ours, or none because the guard was here.
        _ => match backup.previous.clone() {
            None => Now::TaskManager,
            Some(value) if pc.is_gone(&value) => Now::PreviousIsGone(value),
            Some(value) => Now::Previous(value),
        },
    };
    put(pc, now.value())?;
    Ok(now)
}

impl Now {
    /// What the registry says then.
    fn value(&self) -> Option<&Value> {
        match self {
            Self::TaskManager | Self::PreviousIsGone(_) => None,
            Self::Previous(value) | Self::OtherTool(value) => Some(value),
        }
    }
}

/// Looks at what Windows really does now.
fn look(pc: &impl Pc, now: Now) -> std::result::Result<Now, OffError> {
    // Nobody loses his tool because Windows was busy for a moment.
    let started = pc.what_starts().or_else(|_| pc.what_starts());
    match (started, now) {
        (Ok(Started::Launcher), Now::Previous(value)) => {
            // The backup was damaged. This is no other tool.
            put(pc, None)?;
            look(pc, Now::PreviousIsGone(value))
        }
        (Ok(Started::Launcher), _) => Err(OffError::WrongProgram(pc.install().launcher())),
        (Ok(Started::Other(program)), Now::TaskManager | Now::PreviousIsGone(_)) => {
            Err(OffError::WrongProgram(program))
        }
        (Err(_), Now::Previous(value)) => {
            // Its program exists but does not run. If that is the reason, one gets a task manager
            // only without it.
            put(pc, None)?;
            if pc.what_starts().is_ok() {
                return look(pc, Now::PreviousIsGone(value));
            }
            put(pc, Some(&value))?;
            Ok(Now::Previous(value))
        }
        // Whatever another tool starts is right. And if nothing starts although nobody has told
        // Windows to start something else, that is not our doing, and trying again does not help.
        (_, now) => Ok(now),
    }
}

/// See [`super::undo_unfinished`].
pub(super) fn undo_unfinished(pc: &impl Pc) -> std::result::Result<Option<Now>, OffError> {
    let [machine, _] = pc.views();
    match State::read(machine)? {
        State::Off | State::On => Ok(None),
        State::TurningOn | State::TurningOff => off(pc).map(Some),
    }
}

/// See [`super::register_tasks`].
pub(super) fn register_tasks(pc: &impl Pc, launchers: &[[u8; 32]]) -> Result<()> {
    let [machine, _] = pc.views();
    if State::read(machine)? == State::Off && Replacement::of(machine)? != Replacement::Ours {
        return Ok(());
    }
    pc.register_tasks(launchers)
}

/// See [`super::check_launcher`].
pub(super) fn check_launcher(pc: &impl Pc) -> Result<()> {
    let [machine, _] = pc.views();
    pc.self_check(Who::Administrator)?;
    pc.self_check(Who::User)?;
    if Replacement::of(machine)? != Replacement::Ours {
        return Ok(());
    }
    let test = pc
        .live_test(Who::Administrator)
        .and_then(|()| pc.live_test(Who::User));
    // The guard may have been faster.
    match Replacement::of(machine)? {
        Replacement::Ours => test,
        _ => Ok(()),
    }
}

impl From<WinError> for OnError {
    fn from(error: WinError) -> Self {
        Self::Undone(error)
    }
}

fn reason(error: &OffError) -> WinError {
    match error {
        OffError::Windows(error) => *error,
        OffError::WrongProgram(_) => {
            WinError::new("undo an earlier replacement", ERROR_INVALID_FUNCTION)
        }
    }
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
