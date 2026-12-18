//! The real desktop of the signed-in user, for a copy that only he has.

use super::app::{self, Running};
use super::{disk, shortcut};
use crate::per_user::{Desktop, is_same_file};
use crate::problem::Problem;
use crate::steps::Failed;
use std::path::{Path, PathBuf};
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::names::PRODUCT;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::folders::start_menu;
use tasklumen_update::win::proof;

pub struct SignedIn;

impl Desktop for SignedIn {
    fn running(&self) -> Result<Running> {
        app::running()
    }

    fn status(&self, app: &Path) -> Option<AppStatus> {
        app::status(|image| is_same_file(image, app))
    }

    fn close(&self, app: &Path) -> Result<bool> {
        app::close(|image| is_same_file(image, app))
    }

    fn start(&self, app: &Path) -> std::result::Result<(), Problem> {
        app::start(app, &[]).map(drop)
    }

    fn prove(&self, app: &Path, old: Option<&AppStatus>) -> std::result::Result<(), Failed> {
        // The files were exchanged, so this path leads to the new version.
        let is_new = |image: &Path| is_same_file(image, app);
        let (started, result) = app::prove(app, is_new, old);
        let Err(problem) = result else {
            return Ok(());
        };
        match started.map_or(Ok(()), |started| proof::end(started, is_new)) {
            Ok(()) => Err(Failed::Undone(problem)),
            Err(error) => Err(Failed::Stuck(problem, Box::new(error.into()))),
        }
    }

    fn write_shortcut(&self, app: &Path) -> Result<()> {
        shortcut::write(&shortcut_path()?, app, &[])
    }

    fn remove_shortcut(&self) -> Result<()> {
        disk::remove(&shortcut_path()?)
    }
}

fn shortcut_path() -> Result<PathBuf> {
    Ok(start_menu()?.join(format!("{PRODUCT}.lnk")))
}
