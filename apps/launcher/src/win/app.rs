//! Showing the running Tasklumen, or starting it.

use super::facts::Facts;
use super::{Outcome, World, rest};
use crate::decide::Drop;
use crate::entry::Entry;
use std::os::windows::io::AsHandle;
use std::path::Path;
use tasklumen_ipc::names::{arg, exit, object};
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::file::FileId;
use tasklumen_ipc::win::instance::{self, Found, Handover};
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::random;
use tasklumen_ipc::win::shell::{self, Speed};
use tasklumen_ipc::win::wait::wait_any;

/// Ends as soon as the window is there. For the icon in the tray nobody waits.
pub(super) fn show(world: &World, facts: &Facts, drop: Drop) -> Outcome {
    let quiet = facts.ctx.entry == Entry::Tray;
    let otherwise = if quiet {
        Outcome::Failed
    } else {
        Outcome::Inbox
    };
    let Some(app) = &facts.app else {
        return otherwise;
    };
    let start = |arguments: &[&str], speed| match drop {
        Drop::None => shell::start_with_our_rights(app, arguments, speed),
        Drop::ParentProcess => shell::start_as_user(&facts.shell, app, arguments, speed),
    };
    loop {
        match instance::find_at(&world.instance).map(|found| believed(found, app)) {
            // Somebody has the icon already.
            Ok(Found::Running(_) | Found::Unreachable) if quiet => return Outcome::Done,
            Ok(Found::Nobody) if quiet => {
                let started = start(&[arg::TRAY], Speed::Normal);
                return started.map_or(otherwise, |_| Outcome::Done);
            }
            Ok(Found::Nobody) => return start_and_wait(world, start).unwrap_or(otherwise),
            // It is never ended from here, and there is never a second one. A user who asks for a
            // task manager while this one hangs gets that of Windows.
            Ok(Found::Running(running)) => match running.show(None, None, world.until) {
                Ok(Handover::Done) => return Outcome::Done,
                // It has ended at this moment, so there is nobody now.
                Ok(Handover::Gone) if !rest(world.until).is_zero() => {}
                Ok(Handover::Gone | Handover::NoWindow) | Err(_) => return otherwise,
            },
            Ok(Found::Unreachable) | Err(_) => return otherwise,
        }
    }
}

/// Any program of the user can create the entry of the one Tasklumen and answer that its window is
/// there. Only the program that this launcher would start is believed. Another one, also a portable
/// copy, counts as one that nobody can reach, so the user gets Windows Task Manager.
fn believed(found: Found, app: &Path) -> Found {
    match found {
        Found::Running(running) if !is_same_program(&running, app) => Found::Unreachable,
        found => found,
    }
}

fn is_same_program(running: &instance::Running, app: &Path) -> bool {
    let id = |path: &Path| FileId::of_path(path).ok();
    running
        .process
        .image()
        .ok()
        .and_then(|image| Some(id(&image)? == id(app)?))
        .unwrap_or(false)
}

fn start_and_wait(
    world: &World,
    start: impl Fn(&[&str], Speed) -> Result<Process>,
) -> Result<Outcome> {
    let nonce = random::nonce()?;
    let ready = Event::create(&object::ready(nonce))?.event;
    let app = start(&[arg::READY, &nonce.to_string()], Speed::High)?;
    let outcome = match wait_any(
        &[ready.as_handle(), app.as_handle()],
        Some(rest(world.until)),
    )? {
        Some(0) => Outcome::Done,
        // The app goes on starting. If it never gets there, it ends by itself.
        None => Outcome::Inbox,
        Some(_) => match app.exit_code()? {
            // Another one was faster. It has got our request and tells us when its window is
            // there.
            Some(exit::OK) if ready.wait(rest(world.until))? => Outcome::Done,
            Some(exit::OPENED_WINDOWS_TASK_MANAGER) => Outcome::InboxIsOpen,
            _ => Outcome::Inbox,
        },
    };
    Ok(outcome)
}
