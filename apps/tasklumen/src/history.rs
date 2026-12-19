//! The history of 30 days, in one file of the user (`contracts.md` 10).
//!
//! The probe hands every frame to [`Recorder`]. The store comes once the start is settled, from a
//! thread of its own, because nothing before the first frame may wait for the disk (5.2). So the
//! frames of the first moments are not kept. Only the one Tasklumen of the user writes ([C34]).

use crate::{app::Args, files, settings};
use parking_lot::Mutex;
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use tasklumen_core::{
    history::{
        AppHistory, Deletion, Erasing, Gap, GapKind, HistoryControl, HistoryRead as _, HistorySink,
        HistoryState, KEEP_DAYS, LookBack, TimeRange, UserMark, not_recorded,
    },
    model::{AppKey, Mono, ProbeSource, Snapshot, Statics},
    rules::{Frame, Verdict},
};
use tasklumen_history::{PcFacts, SqliteStore};
use tasklumen_ipc::win::{install, registry::Hive};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

/// In the folder of the files of the user.
const FILE: &str = "history.db";

/// There is none before the start is settled, and none in a start that keeps no history.
static STORE: OnceLock<SqliteStore> = OnceLock::new();

/// So often the store writes: every minute with a window, every 5 minutes without one.
static WINDOW_OPEN: AtomicBool = AtomicBool::new(true);

/// Until when the user paused the history, in seconds since 1970, UTC; 0 while it is not paused.
/// Read with every frame, so the pause ends by itself.
static PAUSED_UNTIL: AtomicI64 = AtomicI64::new(0);

/// What the probe sees goes to the store, once there is one.
pub(crate) struct Recorder;

impl HistorySink for Recorder {
    fn push(&mut self, frame: &Frame<'_>, verdict: &Verdict) {
        if let Some(store) = STORE.get() {
            go_on_when_due(store, frame.unix_s);
            store.clone().push(frame, verdict);
        }
    }

    fn user_marked(&mut self, at: Mono, what: UserMark) {
        if let Some(store) = STORE.get() {
            store.clone().user_marked(at, what);
        }
    }
}

/// Whether this start may keep a history, if it is the one Tasklumen of the user. A measurement
/// and a demo keep none, and a test only if it names a folder of its own.
pub(crate) fn wanted(args: &Args) -> bool {
    if args.demo.is_some() || args.startup_bench || args.page_bench {
        return false;
    }
    #[cfg(feature = "fault-switches")]
    if crate::faults::instance().is_some() {
        return crate::faults::data().is_some();
    }
    true
}

/// The start is settled: from now on the history is kept, in memory at once and in the file as
/// soon as it is open.
pub(crate) fn settled(source: Arc<dyn ProbeSource>) {
    let work = move || {
        // Settings shows what the user chose also when no history can be kept.
        let wishes = settings::load().history;
        let Some(pc) = source
            .latest()
            .and_then(|snapshot| facts(&source.statics(), &snapshot))
        else {
            eprintln!("No history is kept: the size of the memory is not known.");
            return;
        };
        let store = SqliteStore::in_memory(pc);
        // A pause from an earlier start lasts until its end, from the first frame on.
        match wishes.paused_until {
            Some(until) if wishes.keep && until > now() => {
                store.pause();
                PAUSED_UNTIL.store(until, Ordering::Relaxed);
            }
            Some(_) => {
                settings::change(|settings| settings.history.paused_until = None);
            }
            None => {}
        }
        if STORE.set(store.clone()).is_err() {
            return;
        }
        store.set_window_open(WINDOW_OPEN.load(Ordering::Relaxed));
        // Behind the programs of the user (`contracts.md` 8.2): nobody waits for this thread.
        store.on_its_thread(|| {
            // SAFETY: the handle always means the calling thread.
            let set =
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            if let Err(error) = set {
                eprintln!("The history writes at normal priority: {error}");
            }
        });
        store.keep_for(wishes.keep_days);
        // Before the file opens, so that it is left out of the file at once.
        let left_out = wishes.not_recorded().into_iter().map(|app| app.key);
        store.leave_out(left_out.collect(), Duration::ZERO);
        let Some(file) = file() else {
            eprintln!("The history is only in memory: Windows did not say where data lie.");
            return;
        };
        if !wishes.keep {
            // Every time: when the user turned it off, another program may have read the file.
            if !store.turn_off(&file, ERASE_AT_MOST) {
                eprintln!("The file of the history is not deleted yet.");
            }
            return;
        }
        // It waits for the disk, and some seconds if the file was damaged.
        if let Err(error) = store.attach(&file, may_convert()) {
            eprintln!("The history is only in memory: {error}");
        }
    };
    if let Err(error) = thread::Builder::new()
        .name("history-open".into())
        .spawn(work)
    {
        eprintln!("No history is kept: {error}");
    }
}

/// On which PC the numbers were measured.
fn facts(statics: &Statics, snapshot: &Snapshot) -> Option<PcFacts> {
    let bytes = snapshot.mem.get()?.total;
    Some(PcFacts {
        os_build: statics.os_build,
        ram_mib: u32::try_from(bytes >> 20).unwrap_or(u32::MAX),
        cpus: statics.cpu.logical,
    })
}

/// Whether the file may get a newer format ([C47]): not while a setup is at work or was
/// interrupted, and not while the program of a per-user update waits beside this one. Until then
/// the version before must be able to read the file. There is one format so far, so nothing waits
/// for a later chance yet.
fn may_convert() -> bool {
    let setup_at_work = install::is_unfinished(&Hive::machine()).unwrap_or(true);
    let program = std::env::current_exe();
    let old_beside = program.is_ok_and(|program| program.with_extension("exe.old").exists());
    !setup_at_work && !old_beside
}

fn file() -> Option<PathBuf> {
    files::folder().map(|folder| folder.join(FILE))
}

/// How long a deletion may take before the settings say that it is still being finished.
const ERASE_AT_MOST: Duration = Duration::from_secs(30);
/// The settings show the size of the file as it was at most this long ago.
const SIZE_AGE: Duration = Duration::from_secs(10);

/// The last deletion that the user asked for.
static ERASING: Mutex<Erasing> = Mutex::new(Erasing::None);

/// The size of the file, and when it was read. It is read on a thread of its own, because the
/// window must not wait for the disk.
static SIZE: Mutex<(Option<u64>, Option<Instant>)> = Mutex::new((None, None));

/// What Settings changes. The settings are saved, and whatever touches the file runs on a thread
/// of its own.
pub(crate) struct Control;

impl HistoryControl for Control {
    fn state(&self) -> HistoryState {
        let wishes = settings::current().history;
        let mut erasing = *ERASING.lock();
        if erasing != Erasing::None && STORE.get().is_some_and(|store| store.status().is_deleting) {
            erasing = Erasing::Running;
        }
        HistoryState {
            keep: wishes.keep,
            keep_days: wishes.keep_days,
            file_bytes: wishes.keep.then(file_size).flatten(),
            erasing,
            paused_until: wishes.paused_until.filter(|_| wishes.keep),
            not_recorded: wishes.not_recorded(),
        }
    }

    /// Until the settings are read, a click changes nothing.
    fn set_keep(&self, keep: bool) {
        let changed = |settings: &mut settings::Settings| {
            settings.history.keep = keep;
            settings.history.paused_until = None;
        };
        if settings::current().history.keep == keep || !settings::change(changed) {
            return;
        }
        // Off ends a pause: what stays in memory goes on.
        if PAUSED_UNTIL.swap(0, Ordering::Relaxed) != 0
            && let Some(store) = STORE.get()
        {
            store.resume();
        }
        if keep {
            *ERASING.lock() = Erasing::None;
            in_background("history-on", |store, file| {
                if let Err(error) = store.attach(&file, may_convert()) {
                    eprintln!("The history is only in memory: {error}");
                }
            });
        } else {
            // What this run holds in memory goes too, so that turning it on again brings nothing
            // back.
            erase(|store, file| {
                let all = store.delete_all(ERASE_AT_MOST);
                store.turn_off(&file, ERASE_AT_MOST) && all
            });
        }
    }

    fn keep_for(&self, days: u32) {
        if !KEEP_DAYS.contains(&days)
            || settings::current().history.keep_days == days
            || !settings::change(|settings| settings.history.keep_days = days)
        {
            return;
        }
        if let Some(store) = STORE.get() {
            store.keep_for(days);
        }
    }

    fn delete(&self, what: Deletion) {
        let now = now();
        // Up to the end of time: a row from a clock that was ahead goes too.
        let since = move |seconds: i64| TimeRange {
            start: now - seconds,
            end: i64::MAX,
        };
        erase(move |store, _| match what {
            Deletion::LastHour => store.delete(since(60 * 60), ERASE_AT_MOST),
            Deletion::LastDay => store.delete(since(24 * 60 * 60), ERASE_AT_MOST),
            Deletion::All => store.delete_all(ERASE_AT_MOST),
        });
    }

    fn pause(&self, until: Option<i64>) {
        let wishes = settings::current().history;
        if !wishes.keep
            || wishes.paused_until == until
            || !settings::change(|settings| settings.history.paused_until = until)
        {
            return;
        }
        PAUSED_UNTIL.store(until.unwrap_or(0), Ordering::Relaxed);
        if let Some(store) = STORE.get() {
            if until.is_some() {
                store.pause();
            } else {
                store.resume();
            }
        }
    }

    fn record(&self, key: &AppKey, name: &str, record: bool) {
        let before = settings::current().history.not_recorded();
        let apps = not_recorded(&before, key, name, record);
        if apps == before || !settings::change(|settings| settings.history.set_not_recorded(&apps))
        {
            return;
        }
        let keys: BTreeSet<AppKey> = apps.into_iter().map(|app| app.key).collect();
        let in_file = keys.clone();
        let started = in_background("history-leave-out", move |store, _| {
            if !store.leave_out(in_file, ERASE_AT_MOST) {
                eprintln!("An app that is not recorded is still in the file.");
            }
        });
        // Without a file only the memory holds it.
        if !started && let Some(store) = STORE.get() {
            store.leave_out(keys, Duration::ZERO);
        }
    }

    /// Reads the file, on the thread that asks.
    fn apps(&self, range: TimeRange) -> AppHistory {
        match STORE.get() {
            Some(store) if settings::current().history.keep => AppHistory {
                apps: store.app_totals(range),
                since: store.recorded_since(),
            },
            _ => AppHistory::default(),
        }
    }

    /// The same.
    fn look_back(&self, range: TimeRange) -> LookBack {
        match STORE.get() {
            Some(store) if settings::current().history.keep => {
                let gaps = store.gaps(range).into_iter();
                let gaps = gaps.filter_map(|(range, why)| {
                    Some(Gap {
                        range,
                        why: GapKind::from_name(why)?,
                    })
                });
                LookBack::read(store, range, gaps.collect())
            }
            _ => LookBack::default(),
        }
    }
}

/// Seconds since 1970, UTC.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs().cast_signed())
}

/// Ends a pause whose time has come, before the frame of that moment is recorded.
fn go_on_when_due(store: &SqliteStore, now: i64) {
    let until = PAUSED_UNTIL.load(Ordering::Relaxed);
    if until == 0 || now < until {
        return;
    }
    if PAUSED_UNTIL
        .compare_exchange(until, 0, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        settings::change(|settings| settings.history.paused_until = None);
        store.resume();
    }
}

/// Runs a deletion. Until the file is really rewritten, the settings say that it is running.
fn erase(how: impl FnOnce(&SqliteStore, PathBuf) -> bool + Send + 'static) {
    let before = std::mem::replace(&mut *ERASING.lock(), Erasing::Running);
    let runs = in_background("history-erase", move |store, file| {
        if !how(store, file) {
            eprintln!("A deletion of the history is not finished yet.");
        }
        // The store says itself whether something is still in the file.
        *ERASING.lock() = Erasing::Done;
        SIZE.lock().1 = None;
    });
    if !runs {
        *ERASING.lock() = before;
    }
}

/// `false`: there is no store, or no thread could be started.
fn in_background(name: &str, work: impl FnOnce(&SqliteStore, PathBuf) + Send + 'static) -> bool {
    let (Some(store), Some(file)) = (STORE.get(), file()) else {
        return false;
    };
    match thread::Builder::new()
        .name(name.into())
        .spawn(move || work(store, file))
    {
        Ok(_) => true,
        Err(error) => {
            eprintln!("The history was not changed: {error}");
            false
        }
    }
}

/// The size of the file and of the part with its newest changes, as far as it is known.
fn file_size() -> Option<u64> {
    let (known, read) = *SIZE.lock();
    if read.is_none_or(|read| read.elapsed() > SIZE_AGE) {
        // Asked again only after the next interval, also if this read takes long.
        SIZE.lock().1 = Some(Instant::now());
        let read = || {
            let Some(file) = file() else {
                return;
            };
            let wal = file.with_extension("db-wal");
            let size = |path: &std::path::Path| fs::metadata(path).map(|data| data.len());
            let bytes = size(&file)
                .ok()
                .map(|bytes| bytes + size(&wal).unwrap_or(0));
            SIZE.lock().0 = bytes;
        };
        if let Err(error) = thread::Builder::new()
            .name("history-size".into())
            .spawn(read)
        {
            eprintln!("The size of the history is not known: {error}");
        }
    }
    known
}

/// The window opened or closed.
pub(crate) fn set_window_open(open: bool) {
    WINDOW_OPEN.store(open, Ordering::Relaxed);
    if let Some(store) = STORE.get() {
        store.set_window_open(open);
    }
}

/// Writes what is still in memory, before the PC sleeps.
pub(crate) fn save(at_most: Duration) {
    if STORE.get().is_some_and(|store| !store.save(at_most)) {
        eprintln!("The last minutes of the history were not written in time.");
    }
}

/// The program ends: writes the rest and lets go of the file. `by_user`: the user ended it, so
/// nobody knows what the PC does afterwards.
pub(crate) fn close(by_user: bool, at_most: Duration) {
    let Some(store) = STORE.get() else {
        return;
    };
    if by_user {
        store.quit();
    }
    if !store.close(at_most) {
        eprintln!("The last minutes of the history were not written in time.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_core::sim::{SimProbe, Story};

    #[test]
    fn a_measurement_and_a_demo_keep_no_history() {
        assert!(wanted(&Args::default()));
        for args in [
            Args {
                startup_bench: true,
                ..Args::default()
            },
            Args {
                page_bench: true,
                ..Args::default()
            },
            Args {
                demo: Some(Story::Calm),
                ..Args::default()
            },
        ] {
            assert!(!wanted(&args), "{args:?}");
        }
    }

    #[test]
    fn a_pause_ends_with_the_frame_of_its_end() {
        let store = SqliteStore::in_memory(PcFacts {
            os_build: 26_100,
            ram_mib: 16_384,
            cpus: 8,
        });
        store.pause();
        PAUSED_UNTIL.store(1_766_003_600, Ordering::Relaxed);
        go_on_when_due(&store, 1_766_003_599);
        assert_eq!(PAUSED_UNTIL.load(Ordering::Relaxed), 1_766_003_600);
        go_on_when_due(&store, 1_766_003_600);
        assert_eq!(PAUSED_UNTIL.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn the_facts_of_the_pc_come_from_the_snapshot() {
        let probe = SimProbe::new(Story::Calm, 7, 1_766_000_000);
        probe.pump(Mono(probe.begins().0 + 2_000));
        let snapshot = probe.latest().unwrap();
        let pc = facts(&probe.statics(), &snapshot).unwrap();
        assert_eq!(pc.os_build, probe.statics().os_build);
        assert_eq!(pc.cpus, probe.statics().cpu.logical);
        assert_eq!(
            u64::from(pc.ram_mib),
            snapshot.mem.get().unwrap().total >> 20
        );
        assert!(pc.ram_mib > 0);
    }
}
