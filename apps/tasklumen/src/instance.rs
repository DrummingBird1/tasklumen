//! The one Tasklumen of this user's Windows session (`contracts.md` 11). A second start hands its
//! request to the running one and ends, so there is never a second window, and only one process
//! will write the history.

use crate::{app::Args, startup};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use tasklumen_core::model::{
    CollectorState, DiskId, GpuId, NicId, Page, PerfView, ProbeSource, Snapshot,
};
use tasklumen_ipc::bounded::{BStr, BVec, Word};
use tasklumen_ipc::ids::Nonce;
use tasklumen_ipc::instance::{AppReply, AppRequest, AppStatus, Input, Stretched, Surface, Why};
use tasklumen_ipc::names::{exit, object};
use tasklumen_ipc::page as wire;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::instance::{Handover, Instance, claim_at, hand_over_at};
use tasklumen_ipc::win::shell::inbox;

/// How long the window may take to accept a request to show itself. The asker gives up after 2
/// seconds, connecting included, and then takes this program for one that hangs.
const ACCEPT: Duration = Duration::from_millis(1500);

/// How often a second start tries again when the first one ends at that very moment.
const TRIES: usize = 3;

/// Becomes the one Tasklumen, or hands the request to the one that runs and ends this process.
///
/// A measurement and a demo have an entry of their own: they never meet the Tasklumen of the user,
/// and a measured start still pays for the entry. `None`: Windows refused the entry, so this start
/// goes on with a window of its own and keeps no history.
pub(crate) fn claim_or_hand_over(args: &Args) -> Option<Instance> {
    let version = AppVersion::this().ok()?;
    let name = name(args);
    for _ in 0..TRIES {
        match claim_at(&name, &version) {
            Ok(Some(instance)) => return Some(instance),
            Ok(None) => {}
            Err(error) => {
                eprintln!("This start cannot be the one Tasklumen: {error}");
                return None;
            }
        }
        // Somebody has the icon in the tray already.
        if args.tray {
            startup::end_process(exit::OK);
        }
        let page = args.page.and_then(to_wire).map(|page| wire::PageRef {
            page,
            sort: None,
            select: None,
        });
        match hand_over_at(&name, page, args.ready) {
            Ok(Handover::Done) => startup::end_process(exit::OK),
            Ok(Handover::Gone) => {}
            Ok(Handover::NoWindow) | Err(_) => break,
        }
    }
    // The running one hangs or belongs to another account, and there is never a second window. The
    // user gets Windows Task Manager.
    let code = match inbox::open_inbox() {
        Ok(opened) => {
            opened.wait();
            exit::OPENED_WINDOWS_TASK_MANAGER
        }
        Err(error) => {
            eprintln!("Windows Task Manager could not be opened: {error}");
            exit::NO_WINDOW
        }
    };
    startup::end_process(code)
}

fn name(args: &Args) -> String {
    #[cfg(feature = "fault-switches")]
    if let Some(name) = crate::faults::instance() {
        return name;
    }
    if args.startup_bench || args.page_bench || args.demo.is_some() {
        format!("{}.{}", object::INSTANCE, std::process::id())
    } else {
        object::INSTANCE.to_owned()
    }
}

/// The instance until its start is settled. Only then does it answer (`contracts.md` 5.3).
pub(crate) struct Pending {
    instance: Instance,
    window: async_channel::Sender<Show>,
}

impl Pending {
    /// Requests to show the window go to `window`, which the thread of the window empties.
    pub(crate) fn new(instance: Instance, window: async_channel::Sender<Show>) -> Self {
        Self { instance, window }
    }
}

/// It stays the one until the process ends.
static HELD: Mutex<Option<Instance>> = Mutex::new(None);

/// The start is settled: tells the launcher, then answers other programs. Not on the thread of the
/// window.
pub(crate) fn settled(
    ready: Option<Nonce>,
    pending: Option<Pending>,
    source: Arc<dyn ProbeSource>,
) {
    let work = move || {
        ready.into_iter().for_each(tell);
        if let Some(pending) = pending {
            serve(pending, source);
        }
    };
    if let Err(error) = thread::Builder::new().name("settled".into()).spawn(work) {
        eprintln!("Nothing tells the launcher that the window is there: {error}");
    }
}

fn serve(pending: Pending, source: Arc<dyn ProbeSource>) {
    let Pending {
        mut instance,
        window,
    } = pending;
    let answer = move |request| match request {
        AppRequest::Show { page, ready } => show(&window, page, ready),
        AppRequest::Status => {
            let surface = if VISIBLE.load(Ordering::Relaxed) {
                Surface::Visible
            } else {
                Surface::Minimized
            };
            Some(AppReply::Status(status(
                source.latest().as_deref(),
                surface,
            )))
        }
        // `tl why` is not built yet. It will get the verdict here.
        AppRequest::Why => None,
    };
    if let Err(error) = instance.serve(answer) {
        // A second start then finds nobody to talk to, and the user gets Windows Task Manager.
        eprintln!("Other programs cannot reach this Tasklumen: {error}");
    }
    HELD.lock().replace(instance);
}

/// A request that the thread of the window answers.
pub(crate) struct Show {
    pub(crate) page: Option<Page>,
    /// The event to set once the window is on the screen.
    pub(crate) ready: Option<Nonce>,
    accepted: mpsc::SyncSender<()>,
}

impl Show {
    /// Answers `Shown`, before the window comes to the front. False: the asker has given up
    /// meanwhile, opened Windows Task Manager, and wants nothing more.
    pub(crate) fn accept(&self) -> bool {
        self.accepted.send(()).is_ok()
    }
}

fn show(
    window: &async_channel::Sender<Show>,
    page: Option<wire::PageRef>,
    ready: Option<Nonce>,
) -> Option<AppReply> {
    let (accepted, answer) = mpsc::sync_channel(1);
    let request = Show {
        // The order and the row are not known yet: the page opens as it is.
        page: page.map(|page| from_wire(page.page)),
        ready,
        accepted,
    };
    window.try_send(request).ok()?;
    answer.recv_timeout(ACCEPT).ok()?;
    Some(AppReply::Shown)
}

/// Tells the launcher, or a second start, that the window is there.
pub(crate) fn tell(ready: Nonce) {
    if let Ok(Some(event)) = Event::open(&object::ready(ready)) {
        let _ = event.set();
    }
}

/// Whether the window is on the screen, for [`AppRequest::Status`].
static VISIBLE: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_visible(visible: bool) {
    VISIBLE.store(visible, Ordering::Relaxed);
}

/// What setup asks before it gives up the version before (`contracts.md` C50).
fn status(snapshot: Option<&Snapshot>, surface: Surface) -> AppStatus {
    let not_yet = Input::Unavailable(Why::NotSampledYet);
    let (processes, cpu, memory) = snapshot.map_or((not_yet, not_yet, not_yet), |snapshot| {
        let cpu_total = snapshot.cpu.get().and_then(|cpu| cpu.total.why());
        (
            input(snapshot.procs.data.why()),
            input(snapshot.cpu.data.why().or(cpu_total)),
            input(snapshot.mem.data.why()),
        )
    });
    // A collector of several disks or cards has an entry for each.
    let mut stretched = BTreeMap::new();
    let mut failed = BTreeMap::new();
    let collectors = snapshot.map_or(&[][..], |snapshot| &snapshot.self_cost.collectors);
    for cost in collectors {
        let Ok(name) = Word::new(&format!("{:?}", cost.collector)) else {
            continue;
        };
        if cost.stretched > 1 {
            let times = stretched.entry(name.clone()).or_insert(cost.stretched);
            *times = cost.stretched.max(*times);
        }
        if cost.state != CollectorState::Working {
            failed.insert(name, ());
        }
    }
    let stretched = stretched
        .into_iter()
        .map(|(collector, times)| Stretched { collector, times });
    AppStatus {
        version: BStr::new(env!("CARGO_PKG_VERSION")).unwrap_or_default(),
        processes,
        cpu,
        memory,
        surface,
        stretched: bounded(stretched),
        failed: bounded(failed.into_keys()),
    }
}

/// As many as fit.
fn bounded<T, const N: usize>(all: impl Iterator<Item = T>) -> BVec<T, N> {
    let mut list = BVec::new();
    for item in all {
        if list.push(item).is_err() {
            break;
        }
    }
    list
}

fn input(why: Option<tasklumen_core::model::Why>) -> Input {
    use tasklumen_core::model::Why as Core;
    let Some(why) = why else {
        return Input::Value;
    };
    Input::Unavailable(match why {
        Core::NotSampledYet => Why::NotSampledYet,
        Core::NotSupported => Why::NotSupported,
        Core::NeedsService => Why::NeedsService,
        Core::AccessDenied => Why::AccessDenied,
        Core::SourceFailed => Why::SourceFailed,
        Core::Paused => Why::Paused,
    })
}

fn from_wire(page: wire::Page) -> Page {
    match page {
        wire::Page::Now => Page::Now,
        wire::Page::Processes => Page::Processes,
        wire::Page::Performance(view) => Page::Performance(match view {
            wire::PerfView::Cpu => PerfView::Cpu,
            wire::PerfView::Memory => PerfView::Memory,
            wire::PerfView::Disk { number, generation } => {
                PerfView::Disk(DiskId { number, generation })
            }
            wire::PerfView::Nic(id) => PerfView::Nic(NicId(id)),
            wire::PerfView::Gpu(id) => PerfView::Gpu(GpuId(id)),
        }),
        wire::Page::AppHistory => Page::AppHistory,
        wire::Page::Startup => Page::Startup,
        wire::Page::Users => Page::Users,
        wire::Page::Details => Page::Details,
        wire::Page::Services => Page::Services,
        wire::Page::MemoryMap => Page::MemoryMap,
        wire::Page::Ports => Page::Ports,
    }
}

/// `None` for a page that other programs cannot ask for.
fn to_wire(page: Page) -> Option<wire::Page> {
    Some(match page {
        Page::Now => wire::Page::Now,
        Page::Processes => wire::Page::Processes,
        Page::Performance(view) => wire::Page::Performance(match view {
            PerfView::Cpu => wire::PerfView::Cpu,
            PerfView::Memory => wire::PerfView::Memory,
            PerfView::Disk(DiskId { number, generation }) => {
                wire::PerfView::Disk { number, generation }
            }
            PerfView::Nic(NicId(id)) => wire::PerfView::Nic(id),
            PerfView::Gpu(GpuId(id)) => wire::PerfView::Gpu(id),
        }),
        Page::AppHistory => wire::Page::AppHistory,
        Page::Startup => wire::Page::Startup,
        Page::Users => wire::Page::Users,
        Page::Details => wire::Page::Details,
        Page::Services => wire::Page::Services,
        Page::MemoryMap => wire::Page::MemoryMap,
        Page::Ports => wire::Page::Ports,
        Page::LookBack | Page::Settings => return None,
    })
}

#[cfg(test)]
mod tests;
