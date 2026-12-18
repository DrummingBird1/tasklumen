//! Doing something in steps that can all be undone.
//!
//! Before a step begins, the journal says so. If setup is stopped in the middle, the next one finds
//! the step there and does not know how far it came. So doing and undoing must both work from
//! every state in between, and a second time.

use crate::journal::{Journal, Operation};
use crate::problem::Problem;
use crate::system::{Doing, System};
use std::cell::{Cell, RefCell};
use std::fmt;
use tasklumen_ipc::instance::AppStatus;
use tasklumen_ipc::last_result::{Failure, LastResult};
use tasklumen_ipc::names::registry;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_update::order::Order;
use tasklumen_update::package::PackedFile;

pub type Action<S, T = ()> = fn(&S, &Change) -> std::result::Result<T, Problem>;

pub struct Step<S> {
    /// As the journal and the result name it.
    pub number: u8,
    pub run: Action<S>,
    /// Back to what was there before, from whatever `run` has left.
    pub undo: Action<S>,
    /// Whether `run` has had its effect.
    pub is_done: Action<S, bool>,
}

/// From one version to another one.
pub struct Change<'a> {
    /// `None` at a first install.
    pub old: Option<AppVersion>,
    pub new: AppVersion,
    /// The files of the new version. Empty if an earlier setup has begun this and the files are
    /// already in their folder.
    pub files: &'a [PackedFile<'a>],
    /// Where the new version stands in the order of all releases.
    pub order: Order,
    /// The answer to the question about looking for new versions, if somebody has answered it.
    pub update_check: Option<bool>,
    pub session: Session,
}

/// What nobody knows any more when setup has been stopped.
#[derive(Default)]
pub struct Session {
    /// What the old app has said about itself before it closed.
    pub old_status: RefCell<Option<AppStatus>>,
    /// Setup has closed the old app, so it must be there again after the way back.
    pub has_closed_app: Cell<bool>,
}

/// A step did not work.
#[derive(Debug, PartialEq, Eq)]
pub enum Failed {
    /// Everything is as before.
    Undone(Problem),
    /// Then the way back did not work either, for the second reason. The journal says where it has
    /// stopped, and the next setup goes on there.
    Stuck(Problem, Box<Problem>),
    /// The new version is there and works, but not everything around it is done. The next setup
    /// goes on there.
    Unfinished(Problem),
}

impl Failed {
    pub fn problem(&self) -> &Problem {
        match self {
            Self::Undone(problem) | Self::Stuck(problem, _) | Self::Unfinished(problem) => problem,
        }
    }
}

/// Nothing had begun yet.
impl<E: Into<Problem>> From<E> for Failed {
    fn from(problem: E) -> Self {
        Self::Undone(problem.into())
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undone(problem) => problem.fmt(f),
            Self::Stuck(problem, then) => write!(f, "{problem}, and on the way back: {then}"),
            Self::Unfinished(problem) => write!(f, "not finished: {problem}"),
        }
    }
}

impl<'a> Change<'a> {
    /// From `old` to `new`, whose files are already there.
    pub fn of(old: Option<AppVersion>, new: AppVersion) -> Self {
        Self {
            old,
            new,
            files: &[],
            order: Order::default(),
            update_check: None,
            session: Session::default(),
        }
    }

    pub fn with(self, files: &'a [PackedFile<'a>], order: Order) -> Self {
        Self {
            files,
            order,
            ..self
        }
    }

    fn journal(&self, operation: Operation, step: u8) -> Journal {
        Journal {
            operation,
            step,
            old: self.old.clone(),
            new: Some(self.new.clone()),
        }
    }

    /// Says in the journal that this step begins.
    pub fn begin(&self, system: &impl System, step: u8) -> Result<()> {
        let operation = match self.old {
            Some(_) => Operation::Upgrade,
            None => Operation::Install,
        };
        self.journal(operation, step).save(system.machine())
    }
}

/// Runs the steps from this number on. If one fails, undoes it and all before it.
pub fn run<S: System>(
    system: &S,
    steps: &[Step<S>],
    change: &Change,
    from: u8,
) -> std::result::Result<(), Failed> {
    for step in steps.iter().filter(|step| step.number >= from) {
        let begun = change.begin(system, step.number).map_err(Problem::from);
        if let Err(problem) = begun.and_then(|()| attempt(system, step, change)) {
            return Err(fail(system, steps, change, step.number, problem));
        }
    }
    Ok(())
}

/// Does a step and makes sure of the effect.
pub fn attempt<S: System>(
    system: &S,
    step: &Step<S>,
    change: &Change,
) -> std::result::Result<(), Problem> {
    (step.run)(system, change)?;
    if (step.is_done)(system, change)? {
        Ok(())
    } else {
        Err(Problem::NoEffect(step.number))
    }
}

/// Writes down why this step has failed, and then goes back.
pub fn fail<S: System>(
    system: &S,
    steps: &[Step<S>],
    change: &Change,
    step: u8,
    problem: Problem,
) -> Failed {
    if change.old.is_some() {
        // A first install has no app that could show it, and must leave nothing. If this does not
        // work, the way back is still more important.
        let failure = Failure {
            step,
            reason: problem.to_string(),
        };
        let _ = write_result(system, &change.new, Some(failure));
    }
    match go_back(system, steps, change, step) {
        Ok(()) => Failed::Undone(problem),
        Err(then) => Failed::Stuck(problem, then.into()),
    }
}

/// Undoes this step and those before it, the last one first. Then nothing is open any more.
pub fn go_back<S: System>(
    system: &S,
    steps: &[Step<S>],
    change: &Change,
    from: u8,
) -> std::result::Result<(), Problem> {
    system.doing(Doing::GoingBack);
    for step in steps.iter().rev().filter(|step| step.number <= from) {
        let journal = change.journal(Operation::Undo, step.number);
        journal.save(system.machine())?;
        (step.undo)(system, change)?;
    }
    Ok(Journal::clear(system.machine())?)
}

/// For the app. It shows this after its next start.
pub fn write_result(
    system: &impl System,
    version: &AppVersion,
    failure: Option<Failure>,
) -> Result<()> {
    let result = LastResult {
        version: version.clone(),
        time: system.unix_now(),
        failure,
    };
    let machine = system.machine();
    machine.create_key(registry::SETUP, Lasting::Always)?;
    let text = Value::from_text(&result.to_string());
    machine.write(registry::SETUP, registry::LAST_RESULT, &text)
}

/// For a step that needs no way back of its own.
pub fn nothing<S>(_: &S, _: &Change) -> std::result::Result<(), Problem> {
    Ok(())
}

/// For a step that fails if it has no effect.
pub fn always<S>(_: &S, _: &Change) -> std::result::Result<bool, Problem> {
    Ok(true)
}
