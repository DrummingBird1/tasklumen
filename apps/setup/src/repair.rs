//! What to do when an earlier setup was stopped in the middle, and when something is broken.

use crate::entry;
use crate::files;
use crate::install;
use crate::journal::{Journal, Plan};
use crate::problem::Problem;
use crate::steps::{Change, Failed};
use crate::system::System;
use crate::uninstall;
use crate::upgrade;

/// Finishes or undoes what the journal names. Afterwards there is exactly one whole version, or
/// none and only our empty folder.
///
/// Going back is no failure: then the version before is there and works. If the new version was
/// in place but did not work, the app shows the reason.
pub fn recover<S: System>(system: &S) -> Result<(), Failed> {
    let Some(journal) = Journal::read(system.machine())? else {
        return Ok(());
    };
    let plan = journal.plan();
    if plan == Plan::Uninstall {
        uninstall::remove(system)?;
        return Ok(entry::remove(system.machine())?);
    }
    // Every other journal names the new version: see `Journal::from_str`. Where that one stands in
    // the order of all releases is in its own setup program.
    let new = journal.new.ok_or(Problem::UnknownJournal(None))?;
    let change = Change::of(journal.old, new);
    match plan {
        Plan::GoBack(step) => upgrade::go_back(system, &change, step).map_err(Failed::Unfinished),
        Plan::RemoveInstall => install::undo(system, &change).map_err(Failed::Unfinished),
        Plan::Continue => match upgrade::go_on(system, &change) {
            Err(Failed::Undone(_)) => Ok(()),
            result => result,
        },
        Plan::Finish => upgrade::settle(system, &change),
        Plan::Uninstall => Ok(()),
    }
}

/// What the button "Modify" in Settings > Apps does, and the app when it finds a journal.
pub fn run<S: System>(system: &S) -> Result<(), Failed> {
    recover(system)?;
    system.undo_unfinished_replacement()?;
    let Some(version) = upgrade::installed(system.machine())? else {
        // Then whatever is here is the rest of a setup that was stopped.
        uninstall::remove_files(system)?;
        uninstall::remove_keys(system.machine())?;
        uninstall::remove_folder(system)?;
        return Ok(());
    };
    // This program has no files to put in the place of damaged ones. So look before anything is
    // changed.
    files::check_version(system, &version)?;
    let change = Change::of(Some(version.clone()), version.clone());
    upgrade::settle(system, &change)?;
    if system.check_launcher().is_err() {
        // A launcher that does not run must not stand in for Windows Task Manager.
        system.turn_replacement_off()?;
    }
    Ok(system.ask_service(&version)?)
}
