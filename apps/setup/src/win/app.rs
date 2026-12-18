//! The app, seen from setup: finding it, closing it, and whether a new version works.

use crate::problem::Problem;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::instance::{AppReply, AppRequest, AppStatus};
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::instance::{self, Found};
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::shell::{self, Shell, Speed, start_as_user};
use tasklumen_update::win::proof::{self, NotProven};

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// How long the app may take to save and to end.
const CLOSE: Duration = Duration::from_secs(10);

/// How long it may take to say how it is.
const ANSWER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Running {
    Nobody,
    /// From this file.
    From(PathBuf),
    /// It belongs to another account.
    Unreachable,
}

/// The one Tasklumen of this Windows session.
pub fn running() -> Result<Running> {
    Ok(match instance::find()? {
        Found::Nobody => Running::Nobody,
        Found::Running(running) => Running::From(running.process.image()?),
        Found::Unreachable => Running::Unreachable,
    })
}

/// Any program of the user can hold the entry of the one Tasklumen. So each question looks again
/// at who holds it, and talks only to a program that `accept` knows by its file.
fn is_accepted(running: &instance::Running, accept: impl Fn(&Path) -> bool) -> bool {
    running.process.image().is_ok_and(|image| accept(&image))
}

/// What it says about itself. `None`: it does not answer, or it is not one that `accept` knows.
pub fn status(accept: impl Fn(&Path) -> bool) -> Option<AppStatus> {
    let Ok(Found::Running(running)) = instance::find() else {
        return None;
    };
    if !is_accepted(&running, accept) {
        return None;
    }
    match running.ask(&AppRequest::Status, ANSWER) {
        Ok(AppReply::Status(status)) => Some(status),
        _ => None,
    }
}

/// Asks it to save and to end, if `accept` knows it. Returns whether it has.
pub fn close(accept: impl Fn(&Path) -> bool) -> Result<bool> {
    match instance::find()? {
        Found::Nobody => Ok(true),
        Found::Running(running) if is_accepted(&running, accept) => running.close(CLOSE),
        Found::Running(_) | Found::Unreachable => Ok(false),
    }
}

/// Starts an app as the signed-in user.
pub fn start(program: &Path, words: &[&str]) -> Outcome<Process> {
    let shell = shell_of_the_user()?;
    Ok(start_as_user(&shell, program, words, Speed::Normal)?)
}

fn shell_of_the_user() -> Outcome<Shell> {
    match shell::find() {
        Shell::Missing(error) => Err(Problem::NoUser(error)),
        shell => Ok(shell),
    }
}

/// Starts an app as the signed-in user and waits until it has shown that it works. `is_new` says
/// whether a program belongs to the new version. Returns its process too, because one that does
/// not work may still run.
pub fn prove(
    program: &Path,
    is_new: impl Fn(&Path) -> bool,
    old: Option<&AppStatus>,
) -> (Option<ProcId>, Outcome) {
    let shell = match shell_of_the_user() {
        Ok(shell) => shell,
        Err(problem) => return (None, Err(problem)),
    };
    let mut id = None;
    let start = |words: &[&str]| {
        let app = start_as_user(&shell, program, words, Speed::Normal)?;
        id = Some(app.id()?);
        Ok(app)
    };
    let result = proof::prove(start, is_new, old).map_err(|reason| match reason {
        NotProven::OtherCopy => Problem::OtherCopy,
        reason => Problem::NotProven(reason),
    });
    (id, result)
}
