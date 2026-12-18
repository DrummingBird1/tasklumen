//! The copy that only one user has.
//!
//! It needs no administrator. So nothing protects it from the other programs of that user, and
//! nobody claims that. Setup exchanges the files as the app does it when it updates itself. That
//! has a way back of its own, also after a power cut, so there is no journal here.

use crate::entry::{self, Commands, Entry};
use crate::install::ask_if_older;
use crate::problem::Problem;
use crate::steps::Failed;
use crate::system::{Doing, Kind, Question};
use crate::ui::Ui;
use crate::win::app::Running;
use crate::win::disk;
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::names::{file, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Context, Result};
use tasklumen_ipc::win::file::{FileId, sha256_of};
use tasklumen_ipc::win::registry::Registry;
use tasklumen_update::package::PackedFile;
use tasklumen_update::win::exchange::{Exchange, tidy};

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// Only the installed copy can use these programs.
const NOT_NEEDED: [&str; 5] = [
    file::LAUNCHER,
    file::ELEVATE,
    file::SERVICE,
    file::SETUP,
    file::SHIM,
];

/// So many copies are closed one after the other before setup gives up.
const MOST_APPS: u32 = 10;

/// The Tasklumen of the signed-in user, and his Start menu.
pub trait Desktop {
    fn running(&self) -> Result<Running>;

    /// What the running app says about itself, if it is this one. `None`: it does not answer, or
    /// another program holds the entry.
    fn status(&self, app: &Path) -> Option<AppStatus>;

    /// Asks the running app to save and to end, if it is this one. Returns whether it has.
    fn close(&self, app: &Path) -> Result<bool>;

    fn start(&self, app: &Path) -> Outcome;

    /// Starts the app and waits until it has shown that it works. One that does not is ended
    /// again. [`Failed::Stuck`] if that was not possible either.
    fn prove(&self, app: &Path, old: Option<&AppStatus>) -> std::result::Result<(), Failed>;

    fn write_shortcut(&self, app: &Path) -> Result<()>;
    fn remove_shortcut(&self) -> Result<()>;
}

/// The version of the copy in this folder. `None`: there is no app, or nobody knows its version.
pub fn installed(folder: &Path, user: &impl Registry) -> Result<Option<AppVersion>> {
    if disk::kind(&folder.join(file::APP))? != Kind::File {
        return Ok(None);
    }
    let version = user.text(registry::UNINSTALL, entry::VERSION)?;
    Ok(version.and_then(|version| AppVersion::new(&version).ok()))
}

pub struct PerUser<'a, D, R> {
    pub folder: PathBuf,
    /// `HKEY_CURRENT_USER`
    pub user: &'a R,
    pub desktop: &'a D,
    pub ui: &'a dyn Ui,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// There was no copy before. Nobody has started it yet.
    Installed,
    /// Every file was right already.
    Same,
    /// Other files than those of this version were there. The app of this version is running.
    Changed,
}

/// The app that was running, if setup has closed it.
#[derive(Default)]
struct Closed {
    has_closed: Cell<bool>,
    status: RefCell<Option<AppStatus>>,
}

impl<D: Desktop, R: Registry> PerUser<'_, D, R> {
    /// Installs the version of this program, whatever is there now.
    pub fn run(
        &self,
        own: &AppVersion,
        files: &[PackedFile],
        update_check: Option<bool>,
    ) -> std::result::Result<Done, Failed> {
        let is_needed = |file: &&PackedFile| !NOT_NEEDED.contains(&file.name);
        let files: Vec<_> = files.iter().filter(is_needed).copied().collect();
        if disk::kind(&self.folder)? != Kind::Nothing {
            let marker = self.folder.join(file::PORTABLE);
            if disk::kind(&marker)? != Kind::Nothing {
                return Err(Problem::NotOurs(marker).into());
            }
            // After a power cut the old version may have to come back first.
            tidy(&self.folder)?;
        }
        if disk::kind(&self.app())? == Kind::Nothing {
            self.first(own, &files, update_check)?;
            return Ok(Done::Installed);
        }
        if self.is_right(&files)? {
            self.settle(own, &files)?;
            return Ok(Done::Same);
        }
        if let Some(installed) = installed(&self.folder, self.user)? {
            ask_if_older(|question| self.ui.ask(question), &installed, own)?;
        }
        let closed = Closed::default();
        let result = self.change(own, &files, &closed);
        if result.is_err()
            && closed.has_closed.get()
            && self.desktop.running() == Ok(Running::Nobody)
        {
            // If it does not start, the files are still the old ones. The user is told.
            let _ = self.desktop.start(&self.app());
        }
        result.map(|()| Done::Changed)
    }

    /// After a first install. Returns whether the app of this copy is running.
    pub fn start(&self) -> Outcome<bool> {
        loop {
            match self.desktop.running()? {
                Running::Nobody => break,
                Running::From(image) if is_same_file(&image, &self.app()) => return Ok(true),
                _ if !self.ui.ask(Question::OtherCopy) => return Ok(false),
                _ => {}
            }
        }
        if self.ui.is_silent() {
            return Ok(false);
        }
        self.ui.doing(Doing::Starting);
        self.desktop.start(&self.app()).map(|()| true)
    }

    fn app(&self) -> PathBuf {
        self.folder.join(file::APP)
    }

    fn is_right(&self, files: &[PackedFile]) -> Result<bool> {
        for file in files {
            if disk::sha256(&self.folder.join(file.name))? != Some(sha256_of(file.bytes)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn first(
        &self,
        own: &AppVersion,
        files: &[PackedFile],
        update_check: Option<bool>,
    ) -> std::result::Result<(), Failed> {
        self.ui.doing(Doing::Copying);
        fs::create_dir_all(&self.folder).context("create the folder of Tasklumen")?;
        let exchange = match Exchange::new(&self.folder, files) {
            Ok(exchange) => exchange,
            Err(error) => {
                // Only if it is empty.
                let _ = disk::remove_folder(&self.folder);
                return Err(error.into());
            }
        };
        let write = || {
            self.settle(own, files)?;
            match update_check {
                Some(answer) => entry::write_answer(self.user, answer),
                None => Ok(()),
            }
        };
        let Err(error) = write() else {
            drop(exchange);
            // The app does this too, if it does not work now.
            let _ = tidy(&self.folder);
            return Ok(());
        };
        let undo = || {
            self.desktop.remove_shortcut()?;
            entry::remove(self.user)?;
            exchange.undo()?;
            disk::remove_folder(&self.folder)
        };
        Err(match undo() {
            Ok(_) => Failed::Undone(error.into()),
            Err(then) => Failed::Stuck(error.into(), Box::new(then.into())),
        })
    }

    /// From other files to these. The old ones stay until the new app has shown that it works.
    fn change(
        &self,
        own: &AppVersion,
        files: &[PackedFile],
        closed: &Closed,
    ) -> std::result::Result<(), Failed> {
        self.close(closed)?;
        self.ui.doing(Doing::Copying);
        let exchange = Exchange::new(&self.folder, files)?;
        self.ui.doing(Doing::Starting);
        if let Err(failed) = self
            .desktop
            .prove(&self.app(), closed.status.borrow().as_ref())
        {
            self.ui.doing(Doing::GoingBack);
            return Err(match exchange.undo() {
                Ok(()) => failed,
                Err(then) => Failed::Stuck(failed.problem().clone(), Box::new(then.into())),
            });
        }
        drop(exchange);
        self.ui.doing(Doing::Finishing);
        let _ = tidy(&self.folder);
        self.settle(own, files)
            .map_err(|error| Failed::Unfinished(error.into()))?;
        if self.ui.is_silent() && !closed.has_closed.get() {
            // Nobody has asked for the window that has just shown that the new version works.
            let _ = self.desktop.close(&self.app());
        }
        Ok(())
    }

    /// Closes the app of this copy. The user is asked to close another one.
    fn close(&self, closed: &Closed) -> Outcome {
        self.ui.doing(Doing::Closing);
        for _ in 0..MOST_APPS {
            match self.desktop.running()? {
                Running::Nobody => return Ok(()),
                Running::From(image) if is_same_file(&image, &self.app()) => {
                    let status = self.desktop.status(&self.app());
                    if !self.desktop.close(&self.app())? {
                        return Err(Problem::AppStays);
                    }
                    closed.status.replace(status);
                    closed.has_closed.set(true);
                }
                _ if !self.ui.ask(Question::OtherCopy) => return Err(Problem::OtherCopy),
                _ => {}
            }
        }
        // Something starts the old app again and again.
        Err(Problem::AppStays)
    }

    /// What Windows knows about this copy.
    fn settle(&self, own: &AppVersion, files: &[PackedFile]) -> Result<()> {
        let sizes = files.iter().map(|file| file.bytes.len() as u64);
        let entry = Entry {
            version: own,
            folder: &self.folder,
            size: sizes.fold(0, u64::saturating_add),
            commands: Commands::App(&self.app()),
        };
        entry::write(self.user, &entry)?;
        self.desktop.write_shortcut(&self.app())
    }
}

/// The path of a running program may be another one to the same file, for example if the profile of
/// the user is on another drive.
pub fn is_same_file(one: &Path, other: &Path) -> bool {
    matches!((FileId::of_path(one), FileId::of_path(other)), (Ok(one), Ok(other)) if one == other)
}

#[cfg(test)]
mod tests;
