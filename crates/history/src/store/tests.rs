//! The whole store, on a PC whose clocks and measurements the test sets.

mod answers;
mod crash;
mod damage;
mod erase;
mod limits;
mod month;
mod pc;

use super::*;
use crate::SqliteReader;
use pc::Pc;
use std::{env, fs, path::PathBuf, process::Command, time::Instant};
use tempfile::TempDir;

/// 2027-01-15 08:00 UTC. A bucket of every tier begins here.
const START: i64 = 1_800_000_000;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Far more than anything takes, also on a busy PC.
const LONG: Duration = Duration::from_secs(60);

const FACTS: PcFacts = PcFacts {
    os_build: 26_100,
    ram_mib: 16_384,
    cpus: 4,
};

/// The title of every window. It must never be in a file.
const PRIVATE_TEXT: &str = "a letter to nobody";

/// A PC, the store that records it, and one that has everything in memory all the time.
struct Bench {
    folder: TempDir,
    pc: Pc,
    limits: Limits,
    store: SqliteStore,
    model: MemStore,
    verdict: Verdict,
}

impl Bench {
    /// With a file that is open, after the first look.
    fn new() -> Self {
        let bench = Self::in_memory(Pc::new(START));
        bench.attach().unwrap();
        bench
    }

    /// With a file that is already there, and not open yet.
    fn with_file(content: &[u8], unix_s: i64) -> Self {
        let bench = Self::in_memory(Pc::new(unix_s));
        fs::write(bench.file(), content).unwrap();
        bench
    }

    fn in_memory(pc: Pc) -> Self {
        let _ = log::set_logger(&Printer);
        log::set_max_level(log::LevelFilter::Warn);
        let limits = Limits {
            patience: Duration::from_millis(100),
            ..Limits::default()
        };
        let mut bench = Self {
            folder: tempfile::tempdir().unwrap(),
            pc,
            limits,
            store: SqliteStore::with_limits(FACTS, limits),
            model: MemStore::default(),
            verdict: Verdict::checking(),
        };
        bench.first_look();
        bench
    }

    fn first_look(&mut self) {
        self.store.set_window_open(true);
        let first = self.pc.first();
        self.push(&Frame::from(&first));
    }

    fn push(&mut self, frame: &Frame<'_>) {
        self.store.push(frame, &self.verdict);
        self.model.push(frame, &self.verdict);
    }

    fn file(&self) -> PathBuf {
        self.folder.path().join("history.db")
    }

    fn attach(&self) -> Result<(), StoreError> {
        self.store.attach(&self.file(), false)
    }

    /// After each minute it waits for the thread, so the test is the same on a slow PC.
    fn record(&mut self, seconds: i64) {
        for second in 1..=seconds {
            let snapshot = self.pc.after(1000);
            self.push(&Frame::from(&snapshot));
            if second % MINUTE == 0 || second == seconds {
                self.wait();
            }
        }
    }

    /// Until the thread has done everything that it was told.
    fn wait(&self) {
        if self.store.0.orders.get().is_some() {
            let (done, is_done) = mpsc::channel();
            self.store.on_its_thread(move || {
                let _ = done.send(());
            });
            is_done.recv_timeout(LONG).unwrap();
        }
    }

    fn save(&self) {
        assert!(self.store.save(LONG));
    }

    /// The program ends. `between` is what happens until it starts again.
    fn restart(&mut self, between: impl FnOnce(&mut Pc)) {
        assert!(self.store.close(LONG));
        between(&mut self.pc);
        self.store = SqliteStore::with_limits(FACTS, self.limits);
        // So what comes now is not added to the same part of a bucket.
        self.model.pause();
        self.model.resume();
        self.first_look();
        self.attach().unwrap();
    }

    fn now(&self) -> i64 {
        self.pc.second()
    }

    fn last(&self, seconds: i64) -> TimeRange {
        TimeRange {
            start: self.now() - seconds,
            end: self.now(),
        }
    }

    fn reader(&self) -> SqliteReader {
        SqliteReader::open(&self.file()).unwrap()
    }

    /// Until the status is like this. Nobody sends a frame meanwhile.
    fn wait_until(&self, is_so: impl Fn(&Status) -> bool) {
        let start = Instant::now();
        while !is_so(&self.store.status()) {
            assert!(start.elapsed() < LONG, "{:?}", self.store.status());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The names of the files in which this text stands.
    fn files_with(&self, text: &str) -> Vec<String> {
        let mut found = Vec::new();
        for name in self.files() {
            // Windows does not let us read these while they are in use. One has only the numbers of
            // pages, and the other one is empty.
            if name.ends_with("-shm") || name.ends_with("-lock") {
                continue;
            }
            let bytes = fs::read(self.folder.path().join(&name)).unwrap();
            let mut places = bytes.windows(text.len());
            if places.any(|place| place == text.as_bytes()) {
                found.push(name);
            }
        }
        found
    }

    fn files(&self) -> Vec<String> {
        let entries = self.folder.path().read_dir().unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.collect()
    }

    fn is_in_use(&self) -> bool {
        self.store.status()
            == Status {
                file: FileState::InUse,
                is_deleting: false,
                replaced: None,
            }
    }
}

/// Says where a test that runs in a process of its own finds its files.
const FOLDER: &str = "TASKLUMEN_TEST_FOLDER";

/// Runs one of the ignored tests in a process of its own.
fn alone(test: &str, folder: &Path) -> Command {
    let mut process = Command::new(env::current_exe().unwrap());
    let test = format!("store::tests::{test}");
    process.args([&test, "--exact", "--ignored", "--nocapture"]);
    process.env(FOLDER, folder);
    process
}

/// Shows what the store complains about, if the test fails.
struct Printer;

impl log::Log for Printer {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        println!("{}: {}", record.level(), record.args());
    }

    fn flush(&self) {}
}

/// Numbers that look like chance, and are the same each time.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        // SplitMix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// From `from` to the one before `to`.
    fn between(&mut self, from: i64, to: i64) -> i64 {
        from + (self.next() % (to - from) as u64) as i64
    }

    /// From 0 to 1.
    fn share(&mut self) -> f32 {
        self.between(0, 1001) as f32 / 1000.
    }
}
