//! The first install, and what the downloaded setup does when a version is there already.

use crate::entry;
use crate::files;
use crate::journal::{Journal, number};
use crate::problem::Problem;
use crate::register;
use crate::repair;
use crate::steps::{self, Change, Failed, Step, always};
use crate::system::{App, Doing, Question, System};
use crate::uninstall;
use crate::upgrade;
use tasklumen_ipc::version::AppVersion;
use tasklumen_update::order::Order;
use tasklumen_update::package::PackedFile;

type Outcome<T = ()> = std::result::Result<T, Problem>;

const COPY: u8 = 2;
pub const REGISTER: u8 = 3;
const SERVICE: u8 = 4;
const MENU: u8 = 5;
const SWITCH: u8 = 6;

/// Each step takes away what it has written. Our folder and our keys stay, empty.
fn steps<S: System>() -> [Step<S>; 5] {
    [
        Step {
            number: COPY,
            run: |system, change| {
                let list = files::write_version(system, &change.new, change.files)?;
                files::self_check(system, &change.new, &list)?;
                for place in &files::stable(system) {
                    files::exchange(system, place, &change.new, None)?;
                }
                Ok(())
            },
            undo: |system, _| uninstall::remove_files(system).map(drop),
            is_done: |system, change| Ok(files::check_version(system, &change.new).is_ok()),
        },
        Step {
            number: REGISTER,
            run: |system, change| {
                system.doing(Doing::Service);
                system.register(&change.new)
            },
            undo: |system, _| uninstall::remove_service(system),
            is_done: always,
        },
        Step {
            number: SERVICE,
            run: |system, change| {
                system.ask_service(&change.new)?;
                Ok(system.stop_service()?)
            },
            undo: |system, _| Ok(system.stop_service()?),
            is_done: always,
        },
        Step {
            number: MENU,
            run: |system, change| {
                system.doing(Doing::Finishing);
                system.write_shortcut()?;
                register::write_entry(system, &change.new)?;
                if let Some(answer) = change.update_check {
                    entry::write_answer(system.machine(), answer)?;
                }
                Ok(())
            },
            undo: |system, _| {
                system.remove_shortcut()?;
                Ok(entry::remove(system.machine())?)
            },
            is_done: always,
        },
        Step {
            number: SWITCH,
            run: |system, change| {
                upgrade::raise_order(system.machine(), change.order)?;
                Ok(upgrade::switch(system, &change.new)?)
            },
            undo: |system, _| Ok(uninstall::remove_version_in_use(system.machine())?),
            is_done: |system, change| {
                Ok(upgrade::installed(system.machine())?.as_ref() == Some(&change.new))
            },
        },
    ]
}

/// Nothing is installed, and the journal is empty.
fn first<S: System>(system: &S, change: &Change) -> std::result::Result<(), Failed> {
    match steps::run(system, &steps(), change, COPY) {
        Ok(()) => {
            Journal::clear(system.machine()).map_err(|error| Failed::Unfinished(error.into()))?;
            files::remove_others(system, &change.new);
            Ok(())
        }
        Err(Failed::Undone(problem)) => {
            let removed = uninstall::remove_keys(system.machine())
                .and_then(|()| uninstall::remove_folder(system));
            Err(match removed {
                Ok(_) => Failed::Undone(problem),
                Err(then) => Failed::Stuck(problem, then.into()),
            })
        }
        Err(failed) => Err(failed),
    }
}

/// Removes what an interrupted first install has written. Our folder stays, empty.
pub fn undo<S: System>(system: &S, change: &Change) -> Outcome {
    // All steps, because nobody knows how much of a step before the power cut is on the disk.
    steps::go_back(system, &steps(), change, SWITCH)?;
    uninstall::remove_keys(system.machine())
}

/// What the downloaded setup has done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Installed,
    /// From another version to this one. The app of this version is running.
    Changed,
    /// This version was there. Now every file of it is right.
    Mended,
}

/// Installs the version of this program, whatever is there now. `files` are inside this program, so
/// the user has judged them together with it.
pub fn run<S: System>(
    system: &S,
    own: &AppVersion,
    files: &[PackedFile],
    order: Order,
    update_check: Option<bool>,
) -> std::result::Result<Done, Failed> {
    match repair::recover(system) {
        // Then the files in this program are the remedy.
        Err(Failed::Unfinished(Problem::Damaged(_))) => Journal::clear(system.machine())?,
        result => result?,
    }
    system.undo_unfinished_replacement()?;
    let installed = upgrade::installed(system.machine())?;
    let highest = upgrade::highest_order(system.machine())?;
    if highest.is_some_and(|highest| highest.epoch > order.epoch) {
        return Err(Problem::OldEpoch.into());
    }
    let change = Change {
        update_check,
        ..Change::of(installed.clone(), own.clone()).with(files, order)
    };
    let Some(installed) = installed else {
        return first(system, &change).map(|()| Done::Installed);
    };
    if installed == *own {
        return upgrade::settle(system, &change).map(|()| Done::Mended);
    }
    ask_if_older(|question| system.ask(question), &installed, own)?;
    upgrade::run(system, &change).map(|()| Done::Changed)
}

/// Nobody gets an older version by accident.
pub fn ask_if_older(
    ask: impl FnOnce(Question) -> bool,
    installed: &AppVersion,
    new: &AppVersion,
) -> Outcome {
    if number(installed) > number(new) && !ask(Question::Older { installed, new }) {
        return Err(Problem::Older(installed.clone()));
    }
    Ok(())
}

/// After a first install: the app of this version takes the place of a per-user copy. Returns
/// whether it runs.
pub fn start<S: System>(system: &S, own: &AppVersion) -> Outcome<bool> {
    loop {
        match system.app()? {
            App::Nobody => break,
            App::Installed(_) => return Ok(true),
            // It would go on in front of the new one. In silent mode it may.
            _ if system.is_silent() => return Ok(false),
            App::PerUser if system.close_app()? => {}
            App::PerUser | App::Portable | App::Unreachable => {
                if !system.ask(Question::OtherCopy) {
                    return Ok(false);
                }
            }
        }
    }
    if system.is_silent() {
        return Ok(false);
    }
    system.doing(Doing::Starting);
    system.start_app(own).map(|()| true)
}
