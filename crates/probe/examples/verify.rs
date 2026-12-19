//! Compares the numbers of Tasklumen with those of Windows, while this program makes the PC work.
//!
//! `cargo run --release -p tasklumen-probe --example verify -- [seconds] [--idle] [--csv]`
//!
//! Both sides are read at nearly the same moment, once a second. Windows is only a second opinion,
//! because both can come from the same place in the kernel. So some lines compare with an amount
//! that this program knows itself.
#![cfg(windows)]
#![allow(unsafe_code)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use smallvec::SmallVec;
use std::{
    collections::{BTreeMap, HashMap},
    fs::OpenOptions,
    hint::black_box,
    io::{Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tasklumen_core::{
    history::{HistorySink, UserMark},
    model::{
        ColumnSet, Consumer, Demand, Mono, Page, PerfView, ProbeSource, SignalId, SignalSet,
        Snapshot, Speed, Surface,
    },
    rules::{Frame, Thresholds, Verdict},
};
use tasklumen_probe::{LiveProbe, ProbeOptions, StartInfo};
use windows::{
    Win32::{
        Storage::FileSystem::{
            FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH,
        },
        System::Performance::{
            PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
            PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        },
    },
    core::HSTRING,
};

/// How many threads this program keeps busy, and how much it writes.
const BUSY: usize = 4;
const BLOCK: usize = 1 << 20;
const BLOCKS_PER_SECOND: u64 = 20;
const MEMORY: usize = 512 << 20;

struct Nothing;

impl HistorySink for Nothing {
    fn push(&mut self, _: &Frame<'_>, _: &Verdict) {}
    fn user_marked(&mut self, _: Mono, _: UserMark) {}
}

/// The performance counters of Windows, by their English names.
struct Counters {
    query: PDH_HQUERY,
    counters: HashMap<&'static str, PDH_HCOUNTER>,
}

impl Counters {
    fn open(names: &[&'static str]) -> Self {
        let mut query = PDH_HQUERY::default();
        // SAFETY: Windows writes one handle, and one for each counter.
        unsafe {
            assert_eq!(PdhOpenQueryW(None, 0, &mut query), 0);
            let mut counters = HashMap::new();
            for name in names {
                let mut counter = PDH_HCOUNTER::default();
                let status = PdhAddEnglishCounterW(query, &HSTRING::from(*name), 0, &mut counter);
                if status == 0 {
                    counters.insert(*name, counter);
                } else {
                    eprintln!("Windows does not have {name} ({status:#x})");
                }
            }
            Self { query, counters }
        }
    }

    fn collect(&self) {
        // SAFETY: the query is open.
        unsafe { PdhCollectQueryData(self.query) };
    }

    /// Every instance with its value. One without instances has an empty name.
    fn all(&self, name: &str) -> Vec<(String, f64)> {
        // The second part is PDH_FMT_NOCAP100: values above 100 stay as they are.
        const FORMAT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);
        let Some(counter) = self.counters.get(name) else {
            return Vec::new();
        };
        let (mut size, mut count) = (0, 0);
        // SAFETY: the counter is open. The second call writes no more than `size` bytes, for which
        // there is room, and the names in it end with a zero.
        unsafe {
            let asked = PdhGetFormattedCounterArrayW(*counter, FORMAT, &mut size, &mut count, None);
            if asked != PDH_MORE_DATA {
                return Vec::new();
            }
            let mut room = vec![0_u64; (size as usize).div_ceil(8) + 512];
            size = size_of_val(room.as_slice()) as u32;
            let first = room.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let asked =
                PdhGetFormattedCounterArrayW(*counter, FORMAT, &mut size, &mut count, Some(first));
            if asked != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(first, count as usize)
                .iter()
                .filter(|item| item.FmtValue.CStatus <= 1)
                .map(|item| {
                    let name = item.szName.to_string().unwrap_or_default();
                    (name, item.FmtValue.Anonymous.doubleValue)
                })
                .collect()
        }
    }

    fn one(&self, name: &str) -> Option<f64> {
        self.all(name).first().map(|(_, value)| *value)
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: the query is open, and nobody uses it any more.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// How far two values may be apart.
#[derive(Clone, Copy)]
enum Allowed {
    /// In the middle, and for 95 of 100 values.
    Points(f64, f64),
    /// A share of the value, in percent. Below the second number, nothing is compared.
    Share(f64, f64),
    /// Like a share, but of everything together. What comes in bursts falls into one second here and
    /// into the next one there.
    Total(f64, f64),
}

/// Our value and the one of Windows.
type Pairs = Vec<(f64, f64)>;

#[derive(Default)]
struct Table(BTreeMap<String, (Pairs, Option<Allowed>)>);

impl Table {
    fn add(&mut self, name: impl Into<String>, allowed: Allowed, ours: f64, other: Option<f64>) {
        let Some(other) = other else { return };
        let (pairs, rule) = self.0.entry(name.into()).or_default();
        pairs.push((ours, other));
        *rule = Some(allowed);
    }

    fn save(&self, path: &Path) {
        let mut text = String::from("value,number,tasklumen,windows\n");
        for (name, (pairs, _)) in &self.0 {
            for (number, (ours, other)) in pairs.iter().enumerate() {
                text += &format!("{name},{number},{ours},{other}\n");
            }
        }
        std::fs::write(path, text).unwrap();
        println!("all values are in {}\n", path.display());
    }

    /// Prints the result. `false`: something is too far apart.
    fn print(&self) -> bool {
        let mut good = true;
        println!(
            "{:<34}{:>7}{:>16}{:>16}{:>10}{:>10}",
            "value", "count", "Tasklumen", "Windows", "middle", "95 %"
        );
        for (name, (pairs, allowed)) in &self.0 {
            let apart = |(ours, other): &(f64, f64)| match allowed {
                Some(Allowed::Share(_, least)) if other.abs().max(ours.abs()) < *least => None,
                Some(Allowed::Share(..)) => {
                    Some((ours - other).abs() / other.abs().max(1e-9) * 100.)
                }
                _ => Some((ours - other).abs()),
            };
            let sum = |side: fn(&(f64, f64)) -> f64| pairs.iter().map(side).sum::<f64>();
            if let Some(Allowed::Total(share, least)) = allowed {
                let (ours, other) = (sum(|pair| pair.0), sum(|pair| pair.1));
                let apart = (ours - other).abs() / other.abs().max(1e-9) * 100.;
                let enough = ours.max(other) >= *least;
                let right = apart <= *share;
                let verdict = match (enough, right) {
                    (false, _) => "nothing to compare",
                    (_, true) => "ok",
                    _ => "TOO FAR",
                };
                good &= right || !enough;
                println!(
                    "{name:<34}{:>7}{ours:>16.2}{other:>16.2}{apart:>10.2}{:>10}  {verdict}",
                    pairs.len(),
                    "in total"
                );
                continue;
            }
            let differences: Vec<f64> = pairs.iter().filter_map(apart).collect();
            let middle = at(&differences, 0.5);
            let most = at(&differences, 0.95);
            let right = match allowed {
                Some(Allowed::Points(a, b)) => middle <= *a && most <= *b,
                Some(Allowed::Share(share, _)) => middle <= *share,
                _ => true,
            };
            let verdict = match (differences.is_empty(), right) {
                (true, _) => "nothing to compare",
                (_, true) => "ok",
                _ => "TOO FAR",
            };
            good &= right || differences.is_empty();
            let side =
                |side: fn(&(f64, f64)) -> f64| at(&pairs.iter().map(side).collect::<Vec<_>>(), 0.5);
            println!(
                "{name:<34}{:>7}{:>16.2}{:>16.2}{middle:>10.2}{most:>10.2}  {verdict}",
                differences.len(),
                side(|pair| pair.0),
                side(|pair| pair.1),
            );
        }
        good
    }
}

fn at(values: &[f64], share: f64) -> f64 {
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    let place = (values.len().saturating_sub(1)) as f64 * share;
    values.get(place.round() as usize).copied().unwrap_or(0.)
}

/// Makes the PC work until it is dropped.
struct Work {
    stop: Arc<AtomicBool>,
    written: Arc<AtomicU64>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl Work {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let written = Arc::new(AtomicU64::new(0));
        let mut threads = Vec::new();
        for _ in 0..BUSY {
            let stop = stop.clone();
            threads.push(thread::spawn(move || {
                let mut number = 0_u64;
                while !stop.load(Ordering::Relaxed) {
                    number = black_box(number.wrapping_mul(31).wrapping_add(7));
                }
            }));
        }
        let (stop_2, written_2) = (stop.clone(), written.clone());
        threads.push(thread::spawn(move || write(&stop_2, &written_2)));
        Self {
            stop,
            written,
            threads,
        }
    }

    fn end(self) {
        self.stop.store(true, Ordering::Relaxed);
        for thread in self.threads {
            thread.join().unwrap();
        }
    }
}

/// Writes past the cache of Windows, again and again into the same 64 MiB.
fn write(stop: &AtomicBool, written: &AtomicU64) {
    let name = format!("tasklumen-verify-{}.tmp", std::process::id());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(
            (FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_DELETE_ON_CLOSE).0,
        )
        .open(std::env::temp_dir().join(name))
        .unwrap();
    let room = vec![1_u8; BLOCK + 4096];
    let begin = room.as_ptr().align_offset(4096);
    let block = &room[begin..begin + BLOCK];
    let start = Instant::now();
    for number in 0_u64.. {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if number % 64 == 0 {
            file.seek(SeekFrom::Start(0)).unwrap();
        }
        file.write_all(block).unwrap();
        written.fetch_add(BLOCK as u64, Ordering::Relaxed);
        let due = Duration::from_millis((number + 1) * 1000 / BLOCKS_PER_SECOND);
        thread::sleep(due.saturating_sub(start.elapsed()));
    }
}

/// Counters that are read at the moment when Tasklumen has read the same thing.
struct Group {
    windows: Counters,
    read: Mono,
    collected: Instant,
    /// How long the last period was, in seconds, here and there.
    ours: f64,
    other: f64,
    ages: Vec<f64>,
}

impl Group {
    fn open(names: &[&'static str]) -> Self {
        Self {
            windows: Counters::open(names),
            read: Mono(0),
            collected: Instant::now(),
            ours: 0.,
            other: 0.,
            ages: Vec::new(),
        }
    }

    /// `true`: there is something new to compare.
    fn is_new(&mut self, read: Mono) -> bool {
        if read == self.read {
            return false;
        }
        let is_first = self.read == Mono(0);
        self.windows.collect();
        self.ours = read.since(self.read).as_secs_f64();
        self.other = self.collected.elapsed().as_secs_f64();
        (self.read, self.collected) = (read, Instant::now());
        !is_first
    }

    /// Compares how much it was in all, for something that comes in bursts.
    fn amount(
        &self,
        table: &mut Table,
        name: impl Into<String>,
        (share, least): (f64, f64),
        ours: f64,
        other: Option<f64>,
    ) {
        let other = other.map(|rate| rate * self.other);
        let allowed = Allowed::Total(share, least);
        table.add(name, allowed, ours * self.ours, other);
    }
}

struct Groups {
    processor: Group,
    speed: Group,
    memory: Group,
    lists: Group,
    disks: HashMap<u32, Group>,
    network: Group,
    tcp: Group,
    graphics: Group,
    processes: Group,
}

impl Groups {
    fn open() -> Self {
        Self {
            processor: Group::open(&[
                r"\Processor Information(_Total)\% Processor Time",
                r"\Processor Information(_Total)\% Privileged Time",
                r"\Processor Information(_Total)\% Interrupt Time",
                r"\Processor Information(_Total)\% DPC Time",
                r"\System\Processes",
                r"\System\Threads",
            ]),
            speed: Group::open(&[
                r"\Processor Information(_Total)\% Processor Utility",
                r"\Processor Information(_Total)\Actual Frequency",
            ]),
            memory: Group::open(&[
                r"\Memory\Available Bytes",
                r"\Memory\Committed Bytes",
                r"\Memory\Commit Limit",
                r"\Memory\Pool Paged Bytes",
                r"\Memory\Pool Nonpaged Bytes",
                r"\Memory\Page Reads/sec",
                r"\Memory\Pages/sec",
            ]),
            lists: Group::open(&[
                r"\Memory\Modified Page List Bytes",
                r"\Memory\Free & Zero Page List Bytes",
                r"\Memory\Standby Cache Core Bytes",
                r"\Memory\Standby Cache Normal Priority Bytes",
                r"\Memory\Standby Cache Reserve Bytes",
            ]),
            disks: HashMap::new(),
            network: Group::open(&[
                r"\Network Interface(*)\Bytes Received/sec",
                r"\Network Interface(*)\Bytes Sent/sec",
            ]),
            tcp: Group::open(&[
                r"\TCPv4\Segments Sent/sec",
                r"\TCPv6\Segments Sent/sec",
                r"\TCPv4\Segments Retransmitted/sec",
                r"\TCPv6\Segments Retransmitted/sec",
            ]),
            graphics: Group::open(&[
                r"\GPU Engine(*)\Utilization Percentage",
                r"\GPU Adapter Memory(*)\Dedicated Usage",
                r"\GPU Adapter Memory(*)\Shared Usage",
            ]),
            processes: Group::open(&[
                r"\Process V2(*)\% Processor Time",
                r"\Process V2(*)\Working Set - Private",
                r"\Process V2(*)\Private Bytes",
                r"\Process V2(*)\Handle Count",
                r"\Process V2(*)\Thread Count",
                r"\Process V2(*)\IO Write Bytes/sec",
            ]),
        }
    }

    /// How old the values are when they arrive.
    fn print_ages(&self) {
        println!("\nage in ms when it arrives: middle, 95 %");
        for (name, group) in [
            ("processor", &self.processor),
            ("speed", &self.speed),
            ("memory", &self.memory),
            ("memory lists", &self.lists),
            ("network", &self.network),
            ("tcp", &self.tcp),
            ("graphics", &self.graphics),
            ("processes", &self.processes),
        ] {
            let (middle, most) = (at(&group.ages, 0.5), at(&group.ages, 0.95));
            println!("{name:<14}{middle:>8.1}{most:>8.1}");
        }
    }

    fn compare(&mut self, table: &mut Table, now: &Snapshot) {
        let groups = [
            (&mut self.processor, Some(now.cpu.at)),
            (&mut self.speed, now.cpu.get().map(|cpu| cpu.utility.at)),
            (&mut self.memory, Some(now.mem.at)),
            (&mut self.lists, now.mem.get().map(|mem| mem.composition.at)),
            (&mut self.network, Some(now.nics.at)),
            (&mut self.tcp, Some(now.net.at)),
            (&mut self.graphics, Some(now.gpus.at)),
            (&mut self.processes, Some(now.procs.at)),
        ];
        for (group, read) in groups {
            if let Some(read) = read.filter(|read| *read != group.read) {
                group.ages.push(now.at.since(read).as_secs_f64() * 1000.);
            }
        }
        self.processor(table, now);
        self.memory(table, now);
        self.disks(table, now);
        self.network(table, now);
        if self.graphics.is_new(now.gpus.at) {
            graphics(table, now, &self.graphics.windows);
        }
        if self.processes.is_new(now.procs.at) {
            processes(table, now, &self.processes);
        }
    }

    fn processor(&mut self, table: &mut Table, now: &Snapshot) {
        use Allowed::{Points, Share};
        let Some(ours) = now.cpu.get() else { return };
        if self.processor.is_new(now.cpu.at) {
            let windows = &self.processor.windows;
            let cpu = |name: &str| windows.one(&format!(r"\Processor Information(_Total)\{name}"));
            let later = cpu("% Interrupt Time").zip(cpu("% DPC Time"));
            for (name, ours, other) in [
                ("cpu.total %", ours.total, cpu("% Processor Time")),
                ("cpu.kernel %", ours.kernel, cpu("% Privileged Time")),
                (
                    "cpu.interrupts %",
                    ours.interrupts,
                    later.map(|(a, b)| a + b),
                ),
            ] {
                if let Some(ours) = ours.value() {
                    table.add(name, Points(1., 3.), ours.percent().into(), other);
                }
            }
            if let Some(counts) = ours.counts.val.value() {
                let other = windows.one(r"\System\Processes");
                table.add("processes", Points(3., 10.), counts.processes.into(), other);
                let other = windows.one(r"\System\Threads");
                table.add("threads", Share(1., 0.), counts.threads.into(), other);
            }
        }
        if self.speed.is_new(ours.utility.at) {
            let cpu = |name: &str| {
                let name = format!(r"\Processor Information(_Total)\{name}");
                self.speed.windows.one(&name)
            };
            if let Some(ours) = ours.utility.val.value() {
                let ours = f64::from(*ours) * 100.;
                table.add(
                    "cpu.utility %",
                    Points(2., 6.),
                    ours,
                    cpu("% Processor Utility"),
                );
            }
            if let Some(ours) = ours.mhz.val.value() {
                table.add(
                    "cpu.mhz",
                    Share(3., 0.),
                    ours.value.into(),
                    cpu("Actual Frequency"),
                );
            }
        }
    }

    fn memory(&mut self, table: &mut Table, now: &Snapshot) {
        let Some(ours) = now.mem.get() else { return };
        let mega = f64::from(1 << 20);
        let mut add = |name: &str, ours: Option<u64>, other: Option<f64>| {
            if let Some(ours) = ours {
                let (name, other) = (
                    format!("memory.{name} MiB"),
                    other.map(|bytes| bytes / mega),
                );
                // The lists change by many MiB within a thousandth of a second.
                let allowed = Allowed::Share(2., 100.);
                table.add(name, allowed, ours as f64 / mega, other);
            }
        };
        if self.lists.is_new(ours.composition.at)
            && let Some(parts) = ours.composition.val.value()
        {
            let memory = |name: &str| self.lists.windows.one(&format!(r"\Memory\{name}"));
            let standby = ["Core", "Normal Priority", "Reserve"]
                .map(|kind| memory(&format!("Standby Cache {kind} Bytes")));
            let standby = standby.into_iter().sum::<Option<f64>>();
            add("standby", Some(parts.standby), standby);
            add(
                "modified",
                Some(parts.modified),
                memory("Modified Page List Bytes"),
            );
            add(
                "free",
                Some(parts.free),
                memory("Free & Zero Page List Bytes"),
            );
        }
        if !self.memory.is_new(now.mem.at) {
            return;
        }
        let memory = |name: &str| self.memory.windows.one(&format!(r"\Memory\{name}"));
        add("available", Some(ours.available), memory("Available Bytes"));
        add(
            "commit",
            ours.commit.into_value(),
            memory("Committed Bytes"),
        );
        add(
            "commit_limit",
            ours.commit_limit.into_value(),
            memory("Commit Limit"),
        );
        add(
            "paged_pool",
            ours.paged_pool.into_value(),
            memory("Pool Paged Bytes"),
        );
        add(
            "nonpaged_pool",
            ours.nonpaged_pool.into_value(),
            memory("Pool Nonpaged Bytes"),
        );
        for (name, ours, other) in [
            (
                "memory.page_reads",
                ours.page_reads,
                memory("Page Reads/sec"),
            ),
            ("memory.pages", ours.pages, memory("Pages/sec")),
        ] {
            if let Some(ours) = ours.value() {
                self.memory
                    .amount(table, name, (3., 500.), (*ours).into(), other);
            }
        }
    }

    fn disks(&mut self, table: &mut Table, now: &Snapshot) {
        use Allowed::Points;
        for ours in now.disks.get().into_iter().flatten() {
            let group = self.disks.entry(ours.id.number).or_insert_with(|| {
                Group::open(&[
                    r"\PhysicalDisk(*)\Disk Read Bytes/sec",
                    r"\PhysicalDisk(*)\Disk Write Bytes/sec",
                    r"\PhysicalDisk(*)\Disk Reads/sec",
                    r"\PhysicalDisk(*)\Disk Writes/sec",
                    r"\PhysicalDisk(*)\% Idle Time",
                    r"\PhysicalDisk(*)\Avg. Disk sec/Transfer",
                ])
            });
            if !group.is_new(ours.at) {
                continue;
            }
            let number = ours.id.number.to_string();
            let other = |name: &str| {
                let all = group.windows.all(&format!(r"\PhysicalDisk(*)\{name}"));
                let is_it = |name: &str| name.split(' ').next() == Some(&number);
                all.into_iter()
                    .find(|(name, _)| is_it(name))
                    .map(|(_, value)| value)
            };
            for (name, least, ours, counter) in [
                ("read B", 1e7, ours.read, "Disk Read Bytes/sec"),
                ("written B", 1e7, ours.write, "Disk Write Bytes/sec"),
                ("reads", 500., ours.read_ops, "Disk Reads/sec"),
                ("writes", 500., ours.write_ops, "Disk Writes/sec"),
            ] {
                if let Some(ours) = ours.value() {
                    let name = format!("disk {number} {name}");
                    group.amount(table, name, (3., least), (*ours).into(), other(counter));
                }
            }
            if let Some(active) = ours.active.value() {
                let busy = other("% Idle Time").map(|idle| 100. - idle.min(100.));
                let name = format!("disk {number} active %");
                table.add(name, Points(2., 10.), active.percent().into(), busy);
            }
            if let Some(latency) = ours.latency.value() {
                let other = other("Avg. Disk sec/Transfer").map(|seconds| seconds * 1000.);
                let name = format!("disk {number} latency ms");
                table.add(name, Points(0.2, 5.), (*latency).into(), other);
            }
        }
    }

    fn network(&mut self, table: &mut Table, now: &Snapshot) {
        let sum = |windows: &Counters, name: &str| -> f64 {
            windows.all(name).iter().map(|(_, value)| value).sum()
        };
        if self.network.is_new(now.nics.at) {
            let nics = now.nics.get().into_iter().flatten();
            let (mut received, mut sent) = (0., 0.);
            for nic in nics {
                received += f64::from(nic.rx.into_value().unwrap_or_default());
                sent += f64::from(nic.tx.into_value().unwrap_or_default());
            }
            for (name, ours, counter) in [
                ("network.received B", received, "Received"),
                ("network.sent B", sent, "Sent"),
            ] {
                let counter = format!(r"\Network Interface(*)\Bytes {counter}/sec");
                let other = Some(sum(&self.network.windows, &counter));
                self.network.amount(table, name, (3., 1e6), ours, other);
            }
        }
        if self.tcp.is_new(now.net.at)
            && let Some(tcp) = now.net.get().and_then(|net| net.tcp.value())
        {
            for (name, ours, counter) in [
                ("tcp.sent", tcp.sent, "Sent"),
                ("tcp.resent", tcp.resent, "Retransmitted"),
            ] {
                let other = ["TCPv4", "TCPv6"].map(|kind| {
                    sum(
                        &self.tcp.windows,
                        &format!(r"\{kind}\Segments {counter}/sec"),
                    )
                });
                let other = Some(other.iter().sum());
                self.tcp.amount(table, name, (3., 300.), ours.into(), other);
            }
        }
    }
}

fn graphics(table: &mut Table, now: &Snapshot, windows: &Counters) {
    let engines = windows.all(r"\GPU Engine(*)\Utilization Percentage");
    let memory = windows.all(r"\GPU Adapter Memory(*)\Dedicated Usage");
    let shared = windows.all(r"\GPU Adapter Memory(*)\Shared Usage");
    for ours in now.gpus.get().into_iter().flatten() {
        let id = ours.id.0;
        let key = format!("luid_0x{:08X}_0x{:08X}", id >> 32, id & 0xFFFF_FFFF);
        // Each engine adds up over all processes. The busiest one counts.
        let mut loads = HashMap::<&str, f64>::new();
        for (name, value) in &engines {
            if let Some(place) = name.find(&key) {
                *loads.entry(&name[place..]).or_default() += value;
            }
        }
        let name = format!("{:?} {:x}", ours.kind, id);
        if let Some(load) = ours.load.value()
            && !loads.is_empty()
        {
            let other = loads.values().copied().fold(0., f64::max);
            let allowed = Allowed::Points(3., 15.);
            table.add(
                format!("{name} load %"),
                allowed,
                load.percent().into(),
                Some(other),
            );
        }
        for (what, ours, all) in [
            ("dedicated", &ours.dedicated, &memory),
            ("shared", &ours.shared, &shared),
        ] {
            let other = all.iter().filter(|(name, _)| name.starts_with(&key));
            let other: f64 = other.map(|(_, bytes)| bytes / f64::from(1 << 20)).sum();
            if let Some(ours) = ours.value() {
                let ours = *ours as f64 / f64::from(1 << 20);
                let allowed = Allowed::Share(1., 50.);
                table.add(format!("{name} {what} MiB"), allowed, ours, Some(other));
            }
        }
    }
}

fn processes(table: &mut Table, now: &Snapshot, group: &Group) {
    use Allowed::{Points, Share};
    let windows = &group.windows;
    let Some(ours) = now.procs.get() else { return };
    let by_pid = |name: &str| -> HashMap<u32, f64> {
        let all = windows.all(&format!(r"\Process V2(*)\{name}"));
        let pid = |name: &str| name.rsplit_once(':')?.1.parse().ok();
        all.iter()
            .filter_map(|(name, value)| Some((pid(name)?, *value)))
            .collect()
    };
    let [cpu, working_set, private, handles, threads, written] = [
        "% Processor Time",
        "Working Set - Private",
        "Private Bytes",
        "Handle Count",
        "Thread Count",
        "IO Write Bytes/sec",
    ]
    .map(by_pid);
    let processors = thread::available_parallelism().map_or(1., |count| count.get() as f64);
    let mega = f64::from(1 << 20);
    for row in &ours.rows {
        let pid = row.id.pid;
        // The idle process is not a program.
        if pid == 0 {
            continue;
        }
        let of = |all: &HashMap<u32, f64>| all.get(&pid).copied();
        if let Some(ours) = row.cpu.value() {
            let other = of(&cpu).map(|percent| percent / processors);
            if other.is_some_and(|other| other > 0.2) || ours.percent() > 0.2 {
                table.add(
                    "each process: cpu %",
                    Points(0.5, 2.),
                    ours.percent().into(),
                    other,
                );
            }
        }
        let bytes = [
            ("each process: own memory MiB", row.ws_private, &working_set),
            ("each process: commit MiB", row.commit, &private),
        ];
        for (name, ours, all) in bytes {
            let other = of(all).map(|bytes| bytes / mega);
            table.add(name, Share(1., 10.), ours as f64 / mega, other);
        }
        table.add(
            "each process: handles",
            Share(1., 20.),
            row.handles.into(),
            of(&handles),
        );
        table.add(
            "each process: threads",
            Share(1., 5.),
            row.threads.into(),
            of(&threads),
        );
        if let Some(rate) = row.io_rate.value() {
            let name = "each process: written B";
            group.amount(table, name, (3., 1e7), rate.write.into(), of(&written));
        }
    }
}

/// What this program knows about itself.
fn own_amounts(
    table: &mut Table,
    now: &Snapshot,
    seen: &mut Option<(Mono, u64)>,
    total: &mut f64,
    written: u64,
) {
    let Some(procs) = now.procs.get() else { return };
    let pid = std::process::id();
    let Some(row) = procs.rows.iter().find(|row| row.id.pid == pid) else {
        return;
    };
    let processors = thread::available_parallelism().map_or(1, usize::from);
    if let Some(cpu) = row.cpu.value() {
        let expected = BUSY as f64 / processors as f64 * 100.;
        let allowed = Allowed::Points(1.5, 4.);
        table.add(
            "known: busy threads %",
            allowed,
            cpu.percent().into(),
            Some(expected),
        );
    }
    if let Some(busiest) = row.max_thread_cpu.value() {
        let allowed = Allowed::Points(5., 15.);
        table.add(
            "known: busiest thread %",
            allowed,
            busiest.percent().into(),
            Some(100.),
        );
    }
    let Some((disk, rate)) = procs.disk.zip(row.disk.value()) else {
        return;
    };
    match seen {
        None => *seen = Some((disk.at, written)),
        Some((at, _)) if *at != disk.at => {
            *at = disk.at;
            *total += f64::from(rate.write) * f64::from(disk.period_ms) / 1000.;
        }
        _ => {}
    }
}

fn own_memory(snapshot: &Snapshot) -> f64 {
    let procs = snapshot.procs.get().unwrap();
    let pid = std::process::id();
    let row = procs.rows.iter().find(|row| row.id.pid == pid).unwrap();
    row.ws_private as f64 / f64::from(1 << 20)
}

fn main() -> ExitCode {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    let words_with_signs = words.clone();
    let idle = words.iter().any(|word| word == "--idle");
    words.retain(|word| !word.starts_with("--"));
    let seconds = words
        .first()
        .map_or(60, |word| word.parse().expect("a number of seconds"));
    let probe = LiveProbe::start(ProbeOptions {
        thresholds: Thresholds::default(),
        history: Box::new(Nothing),
        speed: Speed::Normal,
        on_session_end: Box::new(|| {}),
        on_sleep: Box::new(|| {}),
    })
    .expect("Windows can be read");
    let news = probe.subscribe(Consumer::Window);
    probe.set_demand(
        Consumer::Window,
        Demand {
            surface: Surface::Visible,
            page: Page::Performance(PerfView::Memory),
            columns: ColumnSet::EMPTY,
            rows: SmallVec::new(),
            signals: SignalSet::of(SignalId::ALL),
        },
    );
    probe.settled(StartInfo {
        data_folder: Some(std::env::temp_dir()),
        disk_test: None,
    });
    let mut groups = Groups::open();
    let work = (!idle).then(Work::start);
    let written = || {
        let work = work.as_ref();
        work.map_or(0, |work| work.written.load(Ordering::Relaxed))
    };
    let mut table = Table::default();
    let (mut seen, mut total, mut last) = (None, 0., Mono(0));
    let start = Instant::now();
    let warm = Duration::from_secs(6);
    while start.elapsed() < warm + Duration::from_secs(seconds) {
        news.recv_blocking().expect("the probe runs");
        let Some(now) = probe.latest() else { continue };
        if start.elapsed() < warm {
            continue;
        }
        groups.compare(&mut table, &now);
        if now.procs.at == last {
            continue;
        }
        last = now.procs.at;
        if !idle {
            own_amounts(&mut table, &now, &mut seen, &mut total, written());
        }
    }
    if let Some((_, before)) = seen {
        let expected = (written() - before) as f64 / f64::from(1 << 20);
        let ours = total / f64::from(1 << 20);
        // The last second is missing on one side.
        let allowed = Allowed::Share(1. + 200. / seconds as f64, 0.);
        table.add("known: written MiB", allowed, ours, Some(expected));
    }
    if let Some(work) = work {
        work.end();
    }
    let before = own_memory(&probe.latest().unwrap());
    let memory = black_box(vec![1_u8; MEMORY]);
    thread::sleep(Duration::from_secs(3));
    let after = own_memory(&probe.latest().unwrap());
    drop(memory);
    let expected = MEMORY as f64 / f64::from(1 << 20);
    table.add(
        "known: memory MiB",
        Allowed::Share(1., 0.),
        after - before,
        Some(expected),
    );

    if words_with_signs.iter().any(|word| word == "--csv") {
        table.save(&std::env::temp_dir().join("tasklumen-verify.csv"));
    }
    let good = table.print();
    groups.print_ages();
    let now = probe.latest().unwrap();
    println!("\nwhat each part costs:");
    for part in &now.self_cost.collectors {
        println!(
            "{:<14?}{:?} {:?} {:?}",
            part.collector, part.cost_ms, part.state, part.error
        );
    }
    for id in SignalId::ALL {
        if let Some(why) = now.signal(*id).why() {
            println!("missing: {id} ({why:?})");
        }
    }
    if good {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
