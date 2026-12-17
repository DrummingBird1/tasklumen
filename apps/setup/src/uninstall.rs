//! Removing everything, also what an interrupted setup has left.
//!
//! There is no way back. Every step works on whatever is still there, so after an interruption the
//! next setup starts again with the first one. The same steps undo a first install.

use crate::entry;
use crate::files::{self, InUse};
use crate::journal::{Journal, Operation};
use crate::problem::Problem;
use crate::steps::Failed;
use crate::system::{App, Doing, Kind, Question, System};
use crate::upgrade::{MOST_APPS, installed};
use tasklumen_ipc::names::registry;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::Registry;

type Outcome<T = ()> = std::result::Result<T, Problem>;

const REPLACEMENT: u8 = 2;
const APP: u8 = 3;
const SERVICE: u8 = 4;
const MENU: u8 = 5;
const FILES: u8 = 6;
const KEYS: u8 = 7;

/// What the user has to know afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    /// The app could not remove its own traces, so settings and history are still in the profile
    /// of the user.
    pub data_stays: bool,
    /// Files in use go when Windows starts the next time.
    pub later: bool,
}

/// [`Failed::Undone`] only if nothing was removed.
pub fn run<S: System>(system: &S) -> std::result::Result<Removed, Failed> {
    let has_removed_data = remove(system)?;
    let is_gone = remove_folder(system).map_err(Failed::Unfinished)?;
    // The last thing, because with it the user can start this again.
    entry::remove(system.machine()).map_err(|error| Failed::Unfinished(error.into()))?;
    Ok(Removed {
        data_stays: !has_removed_data,
        later: !is_gone,
    })
}

/// Everything but our folder with the lock in it, and the entry in Settings > Apps. Returns whether
/// the app has removed its own traces.
pub fn remove<S: System>(system: &S) -> std::result::Result<bool, Failed> {
    let machine = system.machine();
    // Whoever has written a journal that we do not know may still have work to do.
    let before = Journal::read(machine)?;
    let version = installed(machine)?;
    let begin = |step| {
        let journal = Journal {
            operation: Operation::Uninstall,
            step,
            old: version.clone(),
            new: None,
        };
        journal.save(machine)
    };
    system.doing(Doing::Removing);

    let begun = begin(REPLACEMENT).map_err(Problem::from);
    if let Err(problem) = begun.and_then(|()| system.turn_replacement_off()) {
        // Without our files Windows would have no task manager. So everything stays as it was.
        let is_undone = match before {
            Some(journal) => journal.save(machine),
            None => Journal::clear(machine),
        };
        return Err(match is_undone {
            Ok(()) => Failed::Undone(problem),
            Err(_) => Failed::Unfinished(problem),
        });
    }
    remove_rest(system, version.as_ref(), begin).map_err(Failed::Unfinished)
}

/// Windows does not need our files any more.
fn remove_rest<S: System>(
    system: &S,
    version: Option<&AppVersion>,
    begin: impl Fn(u8) -> Result<()>,
) -> Outcome<bool> {
    begin(APP)?;
    let has_removed_data =
        close_app(system) && version.is_some_and(|version| system.remove_user_data(version));

    begin(SERVICE)?;
    remove_service(system)?;

    begin(MENU)?;
    system.remove_tasks()?;
    system.remove_shortcut()?;

    begin(FILES)?;
    remove_files(system)?;

    begin(KEYS)?;
    remove_keys(system.machine())?;
    Ok(has_removed_data)
}

/// Returns whether none of our apps runs any more.
fn close_app<S: System>(system: &S) -> bool {
    let mut closes = 0..MOST_APPS;
    loop {
        match system.app() {
            Ok(App::Installed(_)) => {}
            Ok(_) => return true,
            Err(_) => return false,
        }
        let may_go_on = if system.close_app().unwrap_or(false) {
            // Whoever starts it again and again does not keep us from removing the rest.
            closes.next().is_some()
        } else {
            system.ask(Question::AppStays)
        };
        if !may_go_on {
            return false;
        }
    }
}

pub fn remove_service<S: System>(system: &S) -> Outcome {
    system.stop_service()?;
    entry::remove_event_source(system.machine())?;
    // The last one, because it saves both.
    Ok(system.delete_service()?)
}

/// Removes every version, the launcher and the shim. Files in use go later.
pub fn remove_files<S: System>(system: &S) -> Outcome {
    let mut versions = files::versions(system)?;
    // Settings > Apps starts our own file, so it is there as long as anything else is.
    let is_ours = |version: &AppVersion| {
        let folder = system.install().version_folder(version);
        system.own_image().starts_with(folder)
    };
    versions.sort_by_key(is_ours);
    for (place, _) in files::stable(system) {
        for version in &versions {
            system.remove(&files::new_name(&place, version))?;
        }
        files::remove_file(system, &place)?;
    }
    for version in versions {
        files::remove_version(system, &version, InUse::GoLater)?;
    }
    Ok(())
}

/// From now on nothing counts as installed.
pub fn remove_version_in_use(machine: &impl Registry) -> Result<()> {
    for name in [
        registry::INSTALL_DIR,
        registry::CURRENT_VERSION,
        registry::MAX_SEQ,
    ] {
        machine.delete(registry::MACHINE, name)?;
    }
    Ok(())
}

/// Ends the journal and removes our keys.
pub fn remove_keys(machine: &impl Registry) -> Outcome {
    for key in machine.keys(registry::MACHINE)? {
        let key = format!(r"{}\{key}", registry::MACHINE);
        if !key.eq_ignore_ascii_case(registry::SETUP) {
            entry::remove_key(machine, &key)?;
        }
    }
    for name in machine.values(registry::MACHINE)? {
        machine.delete(registry::MACHINE, &name)?;
    }
    // The journal is the last value, so until here the next setup would go on with this.
    machine.delete(registry::SETUP, registry::LAST_RESULT)?;
    Journal::clear(machine)?;
    Ok(entry::remove_key(machine, registry::MACHINE)?)
}

/// Removes our folder and the lock in it. This is the end of a setup, because after it another one
/// may begin. Returns whether the folder is gone.
pub fn remove_folder<S: System>(system: &S) -> Outcome<bool> {
    let folder = system.install().folder();
    if system.kind(folder)? == Kind::Nothing {
        return Ok(true);
    }
    system.remove_lock()?;
    files::remove_folder(system, folder)
}

/// For a setup that has done nothing, for example because it was refused. It has created our folder
/// for its lock, and if nothing is installed, that goes again.
pub fn leave_nothing<S: System>(system: &S) -> Outcome {
    let machine = system.machine();
    if Journal::read(machine)?.is_none() && installed(machine)?.is_none() {
        remove_folder(system)?;
    }
    Ok(())
}
