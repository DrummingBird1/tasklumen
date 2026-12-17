//! From the installed version to another one.
//!
//! The new version is put beside the old one, and one value in the registry decides which one
//! runs. The old files stay untouched until the new app has shown on this PC that it works.

use crate::files::{self, InUse};
use crate::journal::Journal;
use crate::problem::Problem;
use crate::steps::{self, Change, Failed, Step, always, nothing};
use crate::system::{App, Doing, Question, System};
use tasklumen_ipc::names::{file, registry};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_update::order::Order;

type Outcome<T = ()> = std::result::Result<T, Problem>;

pub const COPY: u8 = 3;
pub const SERVICE: u8 = 4;
pub const LAUNCHER: u8 = 5;
const SWITCH: u8 = 6;
const CLOSE: u8 = 7;
const PROVE: u8 = 8;
/// From here on there is no way back.
pub const COMMIT: u8 = 9;

/// So many copies are closed one after the other before setup gives up.
pub const MOST_APPS: u32 = 10;

pub fn steps<S: System>() -> [Step<S>; 6] {
    [
        Step {
            number: COPY,
            run: copy,
            undo: |system, change| {
                files::remove_version(system, &change.new, InUse::GoLater).map(drop)
            },
            is_done: |system, change| Ok(files::check_version(system, &change.new).is_ok()),
        },
        Step {
            number: SERVICE,
            run: |system, change| {
                move_service(system, &change.new)?;
                system.ask_service(&change.new)
            },
            undo: |system, change| {
                let old = old(change)?;
                move_service(system, old)?;
                // Its settings are what they were. If it does not answer now, it did not before.
                let _ = system.ask_service(old);
                Ok(())
            },
            is_done: |system, change| {
                let program = files::program(system, &change.new, file::SERVICE);
                Ok(system.service_program()? == Some(program))
            },
        },
        Step {
            number: LAUNCHER,
            run: exchange_launcher,
            undo: |system, change| {
                let old = old(change)?;
                put_in_place(system, old, Some(&change.new))?;
                system.register(old)
            },
            is_done: |system, change| is_in_place(system, &change.new),
        },
        Step {
            number: SWITCH,
            run: |system, change| {
                system.doing(Doing::Finishing);
                Ok(switch(system, &change.new)?)
            },
            undo: switch_back,
            is_done: |system, change| Ok(installed(system.machine())?.as_ref() == Some(&change.new)),
        },
        Step {
            number: CLOSE,
            run: close_old_app,
            undo: nothing,
            is_done: always,
        },
        Step {
            number: PROVE,
            run: |system, change| {
                system.doing(Doing::Starting);
                let old = change.session.old_status.borrow();
                system.prove_app(&change.new, old.as_ref())
            },
            undo: |system, change| Ok(system.end_programs(&change.new)?),
            is_done: always,
        },
    ]
}

/// The whole way. The journal must be empty.
pub fn run<S: System>(system: &S, change: &Change) -> std::result::Result<(), Failed> {
    steps::run(system, &steps(), change, COPY)?;
    commit(system, change)
}

/// After an interruption between the switch and the commit: everything is there, but the new app
/// must still show that it works.
pub fn go_on<S: System>(system: &S, change: &Change) -> std::result::Result<(), Failed> {
    let steps = steps();
    // The journal keeps its number meanwhile, because the way back must begin behind the switch.
    let again = || {
        for step in steps.iter().filter(|step| step.number <= SWITCH) {
            if (step.is_done)(system, change)? {
                continue;
            }
            if step.number == COPY {
                // Nobody has the files any more.
                return Err(Problem::NoEffect(COPY));
            }
            steps::attempt(system, step, change)?;
        }
        Ok(())
    };
    if let Err(problem) = again() {
        return Err(steps::fail(system, &steps, change, PROVE, problem));
    }
    steps::run(system, &steps, change, CLOSE)?;
    commit(system, change)
}

/// Undoes this step and those before it.
pub fn go_back<S: System>(system: &S, change: &Change, from: u8) -> Outcome {
    steps::go_back(system, &steps(), change, from)
}

fn commit<S: System>(system: &S, change: &Change) -> std::result::Result<(), Failed> {
    settle(system, change)?;
    if system.is_silent() && !change.session.has_closed_app.get() {
        // Nobody has asked for the window that has just shown that the new version works.
        let _ = system.close_app();
    }
    Ok(())
}

/// Makes everything outside the folder of the new version what this version needs, whatever was
/// there before, and gives up the others. After an error the next setup does it again.
pub fn settle<S: System>(system: &S, change: &Change) -> std::result::Result<(), Failed> {
    let settle = || {
        change.begin(system, COMMIT)?;
        system.doing(Doing::Finishing);
        if !change.files.is_empty() && change.old.as_ref() == Some(&change.new) {
            // The service goes on with the files that it has, and we cannot see which.
            system.stop_service()?;
            files::mend_version(system, &change.new, change.files)?;
        }
        files::check_version(system, &change.new)?;
        put_in_place(system, &change.new, change.old.as_ref())?;
        raise_order(system.machine(), change.order)?;
        system.register(&change.new)?;
        switch(system, &change.new)?;
        steps::write_result(system, &change.new, None)?;
        Ok(Journal::clear(system.machine())?)
    };
    settle().map_err(Failed::Unfinished)?;
    files::remove_others(system, &change.new);
    Ok(())
}

fn copy<S: System>(system: &S, change: &Change) -> Outcome {
    let list = files::write_version(system, &change.new, change.files)?;
    files::self_check(system, &change.new, &list)
}

fn old<'a>(change: &'a Change) -> Outcome<&'a AppVersion> {
    // Without an old version this is a first install, and that has its own way back.
    change.old.as_ref().ok_or(Problem::NotAsked)
}

fn move_service<S: System>(system: &S, version: &AppVersion) -> Outcome {
    system.doing(Doing::Service);
    system.stop_service()?;
    system.register(version)
}

fn exchange_launcher<S: System>(system: &S, change: &Change) -> Outcome {
    system.doing(Doing::Launcher);
    // First, because the task that guards the launcher must accept both.
    system.register(&change.new)?;
    put_in_place(system, &change.new, change.old.as_ref())?;
    Ok(system.check_launcher()?)
}

fn put_in_place<S: System>(
    system: &S,
    version: &AppVersion,
    other: Option<&AppVersion>,
) -> Outcome {
    for place in &files::stable(system) {
        files::exchange(system, place, version, other)?;
    }
    Ok(())
}

fn is_in_place<S: System>(system: &S, version: &AppVersion) -> Outcome<bool> {
    let list = files::read_list(system, version)?;
    for (place, name) in &files::stable(system) {
        let wanted = list.as_ref().and_then(|list| list.entry(name));
        let wanted = wanted.map(|entry| entry.sha256);
        if wanted.is_none() || system.sha256(place)? != wanted {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The version in use. `None` also if the value is damaged, because then nothing can start it.
pub fn installed(machine: &impl Registry) -> Result<Option<AppVersion>> {
    let value = machine.read(registry::MACHINE, registry::CURRENT_VERSION)?;
    Ok(value.and_then(|value| value.as_text()?.parse().ok()))
}

/// From now on this version runs, and a per-user copy gives way to it.
pub fn switch(system: &impl System, version: &AppVersion) -> Result<()> {
    let machine = system.machine();
    let folder = system.install().folder().display().to_string();
    machine.create_key(registry::MACHINE, Lasting::Always)?;
    for (name, text) in [
        (registry::CURRENT_VERSION, version.as_str()),
        // The last one. Without it nothing counts as installed.
        (registry::INSTALL_DIR, &folder),
    ] {
        machine.write(registry::MACHINE, name, &Value::from_text(text))?;
    }
    machine.flush(registry::MACHINE)
}

fn switch_back<S: System>(system: &S, change: &Change) -> Outcome {
    let old = old(change)?;
    switch(system, old)?;
    if change.session.has_closed_app.get() && system.app()? == App::Nobody {
        // If it does not start, the files are still the old ones. Whoever started setup is told.
        let _ = system.start_app(old);
    }
    Ok(())
}

fn close_old_app<S: System>(system: &S, change: &Change) -> Outcome {
    system.doing(Doing::Closing);
    for _ in 0..MOST_APPS {
        match system.app()? {
            App::Nobody => return Ok(()),
            // The shortcut was faster than we. This one has to prove itself.
            App::Installed(version) if version == change.new => return Ok(()),
            App::Installed(_) => {
                let status = system.app_status();
                if !system.close_app()? {
                    return Err(Problem::AppStays);
                }
                change.session.old_status.replace(status);
                change.session.has_closed_app.set(true);
            }
            App::PerUser | App::Portable | App::Unreachable => {
                if !system.ask(Question::OtherCopy) {
                    return Err(Problem::OtherCopy);
                }
            }
        }
    }
    // Something starts the old app again and again.
    Err(Problem::AppStays)
}

/// The order of the newest release that was ever installed here. `None`: nobody knows it.
pub fn highest_order(machine: &impl Registry) -> Result<Option<Order>> {
    let value = machine.read(registry::MACHINE, registry::MAX_SEQ)?;
    Ok(value.and_then(|value| Order::from_bytes(value.as_bytes()?)))
}

/// Never lower than before.
pub fn raise_order(machine: &impl Registry, order: Order) -> Result<()> {
    if highest_order(machine)?.is_some_and(|highest| highest >= order) {
        return Ok(());
    }
    machine.create_key(registry::MACHINE, Lasting::Always)?;
    let value = Value::from_bytes(&order.to_bytes());
    machine.write(registry::MACHINE, registry::MAX_SEQ, &value)
}
