//! What a version needs in Windows outside its own files.
//!
//! Only the setup program of a version knows that. A later version may have one more task or one
//! right more for its service, and the setup that installs it is the one of the version before. So
//! the setup that holds the lock starts the other one with [`arg::REGISTER`]. The journal says
//! which part is needed, so nobody can ask for anything else.
//!
//! [`arg::REGISTER`]: tasklumen_ipc::names::arg::REGISTER

use crate::entry::{self, Commands, Entry};
use crate::files;
use crate::journal::{Journal, Operation};
use crate::problem::Problem;
use crate::system::System;
use crate::{install, upgrade};
use tasklumen_ipc::names::file;
use tasklumen_ipc::version::AppVersion;
use tasklumen_update::order::Order;

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// `own` is the version of this program, and `order` its place among all releases. Everything here
/// can be done again.
pub fn run<S: System>(system: &S, own: &AppVersion, order: Order) -> Outcome {
    let journal = Journal::read(system.machine())?.ok_or(Problem::NotAsked)?;
    let (mine, other) = match journal.operation {
        Operation::Install | Operation::Upgrade => (journal.new, journal.old),
        Operation::Undo => (journal.old, journal.new),
        Operation::Uninstall => return Err(Problem::NotAsked),
    };
    if mine.as_ref() != Some(own) {
        return Err(Problem::NotAsked);
    }
    match (journal.operation, journal.step) {
        (Operation::Install, install::REGISTER) => {
            entry::write_event_source(system.machine())?;
            set_up_service(system, own)
        }
        (Operation::Upgrade | Operation::Undo, upgrade::SERVICE) => set_up_service(system, own),
        (Operation::Upgrade, upgrade::LAUNCHER) => {
            let mut launchers = vec![launcher(system, own)?];
            if let Some(other) = other {
                // If the files of the old version are damaged, the guard accepts only the new one.
                launchers.extend(launcher(system, &other));
            }
            Ok(system.register_tasks(&launchers)?)
        }
        (Operation::Undo, upgrade::LAUNCHER) => {
            Ok(system.register_tasks(&[launcher(system, own)?])?)
        }
        (Operation::Upgrade, upgrade::COMMIT) => {
            entry::write_event_source(system.machine())?;
            set_up_service(system, own)?;
            system.register_tasks(&[launcher(system, own)?])?;
            write_entry(system, own)?;
            // If this is the end of an interrupted upgrade, the setup that waits does not know it.
            Ok(upgrade::raise_order(system.machine(), order)?)
        }
        _ => Err(Problem::NotAsked),
    }
}

fn set_up_service<S: System>(system: &S, own: &AppVersion) -> Outcome {
    Ok(system.set_up_service(&files::program(system, own, file::SERVICE))?)
}

/// The hash of the launcher that belongs to a version.
fn launcher<S: System>(system: &S, version: &AppVersion) -> Outcome<[u8; 32]> {
    let list = files::read_list(system, version)?;
    let entry = list.as_ref().and_then(|list| list.entry(file::LAUNCHER));
    let damaged = || Problem::Damaged(files::program(system, version, file::LIST));
    Ok(entry.ok_or_else(damaged)?.sha256)
}

/// The entry in Settings > Apps.
pub fn write_entry<S: System>(system: &S, own: &AppVersion) -> Outcome {
    let size = files::read_list(system, own)?.map_or(0, |list| list.total_size());
    let entry = Entry {
        version: own,
        folder: system.install().folder(),
        size,
        commands: Commands::Setup(&files::program(system, own, file::SETUP)),
    };
    Ok(entry::write(system.machine(), &entry)?)
}
