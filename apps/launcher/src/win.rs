//! What the launcher asks Windows, and what it does.

mod app;
mod facts;
mod message;
pub mod shim;

use crate::decide::{Ctx, Launch, decide};
use crate::entry::Entry;
use facts::Facts;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::ids::Nonce;
use tasklumen_ipc::names::{exit, object};
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::instance;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::shell::inbox::Inbox;

/// How long somebody who has asked for a task manager waits for Tasklumen.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long this program may take to show that it can run here.
const SELF_CHECK: Duration = Duration::from_secs(10);

/// What the launcher returns if it has opened nothing although it should have.
const FAILED: u32 = 1;

/// Where the launcher looks, and what it opens. A test has a world of its own, so it meets neither
/// the Tasklumen of the user nor Windows Task Manager.
pub struct World {
    /// The settings of the PC. They say which version is in use.
    pub machine: Hive,
    /// `None`: ask Windows who has started this program, and where.
    pub caller: Option<Caller>,
    pub install: Result<Install>,
    pub inbox: Result<Inbox>,
    /// The name of the entry of the running Tasklumen.
    pub instance: String,
    /// The end of the patience.
    pub until: Instant,
    /// Tells the user that nothing could be opened.
    pub tell: Box<dyn Fn(WinError) + Send + Sync>,
}

/// Somebody in front of the screen, as a test wants him to be.
pub struct Caller {
    /// This program has administrator rights.
    pub elevated: bool,
    /// The settings of the user who is signed in.
    pub settings: Hive,
}

impl World {
    pub fn of_this_pc() -> Self {
        // The user has begun to wait when Windows created this process.
        let this = Process::current().and_then(|this| this.id());
        let age = this.map(instance::age).unwrap_or_default();
        let now = Instant::now();
        Self {
            machine: Hive::machine(),
            caller: None,
            install: Install::of_this_pc(),
            inbox: Inbox::of_windows(),
            instance: object::INSTANCE.to_owned(),
            until: now.checked_add(PATIENCE.saturating_sub(age)).unwrap_or(now),
            tell: Box::new(message::show),
        }
    }
}

/// How an attempt has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// The window of Tasklumen is there, or whatever else was to be done.
    Done,
    /// Windows Task Manager has to open.
    Inbox,
    /// Tasklumen has already opened Windows Task Manager itself.
    InboxIsOpen,
    /// Nobody has asked for a window, or this was only a test.
    Failed,
}

/// Does what this program was started for. The result is the one of the program: one of [`exit`],
/// or 1 if nothing has opened although it should have.
pub fn run(world: World, entry: Entry) -> u32 {
    let world = Arc::new(world);
    match attempt(&world, entry) {
        Outcome::Done => exit::OK,
        Outcome::Failed => FAILED,
        Outcome::InboxIsOpen => exit::OPENED_WINDOWS_TASK_MANAGER,
        Outcome::Inbox => match open_inbox(&world) {
            Ok(()) if entry == Entry::Inbox => exit::OK,
            Ok(()) => exit::OPENED_WINDOWS_TASK_MANAGER,
            Err(error) => {
                (world.tell)(error);
                FAILED
            }
        },
    }
}

fn open_inbox(world: &World) -> Result<()> {
    let inbox = world.inbox.as_ref().map_err(|error| *error)?;
    inbox.open()?.wait();
    Ok(())
}

/// Works on a thread of its own, because a call of Windows can take longer than somebody waits,
/// such as while an antivirus looks at the app before its first start. Nothing that is still going
/// on then keeps Windows Task Manager from being opened.
fn attempt(world: &Arc<World>, entry: Entry) -> Outcome {
    let (asked, time) = match entry {
        Entry::Ifeo | Entry::Open | Entry::Inbox => (true, Some(rest(world.until))),
        Entry::SelfCheck | Entry::SelfTest(_) => (false, Some(SELF_CHECK)),
        Entry::Tray => (false, None),
    };
    let (tell, hear) = mpsc::channel();
    let its_world = Arc::clone(world);
    let work = move || {
        // Nobody may be there any more to hear it.
        let _ = tell.send(work(&its_world, entry));
    };
    let outcome = match (thread::Builder::new().spawn(work), time) {
        (Ok(_), Some(time)) => hear.recv_timeout(time).ok(),
        (Ok(_), None) => hear.recv().ok(),
        (Err(_), _) => None,
    };
    outcome.unwrap_or(if asked {
        Outcome::Inbox
    } else {
        Outcome::Failed
    })
}

fn work(world: &World, entry: Entry) -> Outcome {
    let facts = Facts::of(world, entry);
    match decide(&facts.ctx) {
        Launch::SelfCheck => Outcome::Done,
        Launch::SelfTest(nonce) => match self_test(&facts.ctx, nonce) {
            Ok(true) => Outcome::Done,
            _ => Outcome::Failed,
        },
        Launch::Inbox(_) => Outcome::Inbox,
        Launch::Nothing(_) => Outcome::Failed,
        Launch::App(drop) => app::show(world, &facts, drop),
    }
}

/// Says with its event whether Ctrl+Shift+Esc would open Tasklumen now. Opens nothing.
fn self_test(ctx: &Ctx, nonce: Nonce) -> Result<bool> {
    let as_if = Ctx {
        entry: Entry::Ifeo,
        // Whoever tests has started this program on purpose.
        bypass_marker: false,
        ..*ctx
    };
    if !matches!(decide(&as_if), Launch::App(_)) {
        return Ok(false);
    }
    match Event::open(&object::self_test(nonce))? {
        Some(event) => event.set().map(|()| true),
        None => Ok(false),
    }
}

fn rest(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}
