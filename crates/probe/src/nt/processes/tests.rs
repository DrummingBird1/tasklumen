use super::*;
use crate::win::{Clock, Process, own_process};
use proptest::prelude::*;
use std::{
    hint::black_box,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::{GetProcessHandleCount, PROCESS_QUERY_LIMITED_INFORMATION};

/// A process in a list that a test makes.
#[derive(Clone)]
struct Made {
    pid: u64,
    created: u64,
    name: &'static str,
    /// Number, time that it used, whether it is suspended.
    threads: Vec<(u64, u64, bool)>,
    disk: (u64, u64),
    flags: u32,
    number: u64,
}

fn made(pid: u64, threads: &[(u64, u64, bool)]) -> Made {
    Made {
        pid,
        created: 1_000 + pid,
        name: "app.exe",
        threads: threads.to_vec(),
        disk: (10 * pid, 20 * pid),
        flags: 0,
        number: pid,
    }
}

const ADDRESS: u64 = 0x7000_0000;

fn put(bytes: &mut [u8], place: usize, value: &[u8]) {
    bytes[place..place + value.len()].copy_from_slice(value);
}

/// Builds the list as the kernel does.
fn list(procs: &[Made], kind: Kind, extra_size: usize) -> Vec<u8> {
    let mut list: Vec<u8> = Vec::new();
    for (count, proc) in procs.iter().enumerate() {
        let begin = list.len();
        let name: Vec<u8> = proc
            .name
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let after_threads = FIXED + proc.threads.len() * kind.thread_size();
        let name_at = after_threads + extra_size;
        let mut entry = vec![0; (name_at + name.len()).next_multiple_of(8)];
        let used: u64 = proc.threads.iter().map(|thread| thread.1).sum();
        put(
            &mut entry,
            fixed::THREADS,
            &(proc.threads.len() as u32).to_le_bytes(),
        );
        put(&mut entry, fixed::CREATED, &proc.created.to_le_bytes());
        put(&mut entry, fixed::USER, &used.to_le_bytes());
        put(&mut entry, fixed::PID, &proc.pid.to_le_bytes());
        put(&mut entry, fixed::BASE_PRIORITY, &8_i32.to_le_bytes());
        put(&mut entry, fixed::CYCLES, &(proc.pid * 7 + 1).to_le_bytes());
        if !name.is_empty() {
            let address = ADDRESS + (begin + name_at) as u64;
            put(
                &mut entry,
                fixed::NAME_LENGTH,
                &(name.len() as u16).to_le_bytes(),
            );
            put(&mut entry, fixed::NAME_ADDRESS, &address.to_le_bytes());
            put(&mut entry, name_at, &name);
        }
        for (place, (number, used, suspended)) in proc.threads.iter().enumerate() {
            let place = FIXED + place * kind.thread_size();
            put(&mut entry, place + thread::USER, &used.to_le_bytes());
            put(&mut entry, place + thread::NUMBER, &number.to_le_bytes());
            let state: u32 = if *suspended { 5 } else { 2 };
            put(&mut entry, place + thread::STATE, &state.to_le_bytes());
            put(&mut entry, place + thread::WAITS_FOR, &state.to_le_bytes());
        }
        if extra_size >= extra::FIRST_PART {
            let place = after_threads;
            put(
                &mut entry,
                place + extra::DISK_READ,
                &proc.disk.0.to_le_bytes(),
            );
            put(
                &mut entry,
                place + extra::DISK_WRITTEN,
                &proc.disk.1.to_le_bytes(),
            );
            put(&mut entry, place + extra::FLAGS, &proc.flags.to_le_bytes());
        }
        if extra_size >= extra::SIZE {
            put(
                &mut entry,
                after_threads + extra::NUMBER,
                &proc.number.to_le_bytes(),
            );
            put(&mut entry, after_threads + extra::JOB, &3_u32.to_le_bytes());
        }
        if count + 1 < procs.len() {
            let next = entry.len() as u32;
            put(&mut entry, fixed::NEXT, &next.to_le_bytes());
        }
        list.extend(entry);
    }
    list
}

/// A reader that gets its lists from a test.
fn read_made(reader: &mut ProcessList, lists: [&[u8]; 2], at: u64) -> Result<RawProcs, Why> {
    let [newer, older] = lists.map(|bytes| Block::written_at(ADDRESS, bytes));
    reader.understand(newer, older, Mono(at))
}

fn reader(extra: Extra) -> ProcessList {
    ProcessList {
        extra: Some(extra),
        ..ProcessList::default()
    }
}

#[test]
fn an_entry_becomes_a_row() {
    let mut secure = made(140, &[(1, 0, false)]);
    secure.name = "Secure System";
    secure.flags = 2 << 1 | 1;
    let mut nameless = made(200, &[]);
    nameless.name = "";
    let bytes = list(
        &[
            made(0, &[(0, 5, false)]),
            made(4, &[(1, 5, false)]),
            made(100, &[(1, 5, true), (2, 6, true)]),
            secure,
            nameless,
        ],
        Kind::Plain,
        extra::SIZE,
    );
    let procs = read_made(&mut reader(Extra::All), [&bytes, &[]], 5).unwrap();
    assert_eq!(procs.idle_cycles, 1);
    assert_eq!(procs.last_number, Some(200));
    assert_eq!(procs.threads_since, None);
    let [system, app, secure, nameless] = procs.rows.as_slice() else {
        panic!("{} rows", procs.rows.len());
    };
    assert_eq!(system.id, ProcId { pid: 4, start: 0 });
    assert_eq!(system.class, ProcClass::System);
    assert_eq!(
        app.id,
        ProcId {
            pid: 100,
            start: 1_100
        }
    );
    assert_eq!(
        (&*app.name, app.user, app.threads),
        ("app.exe", Ticks(11), 2)
    );
    assert!(app.suspended);
    assert_eq!(app.busiest_thread, None);
    assert_eq!(
        app.disk,
        Sig::Value(RawTransfer {
            read: 1_000,
            write: 2_000
        })
    );
    assert_eq!(app.job, Sig::Value(3));
    assert_eq!(secure.class, ProcClass::SecureSystem);
    assert!(!secure.suspended);
    assert_eq!(&*nameless.name, "PID 200");
    assert!(!nameless.suspended, "without threads nobody knows");
}

#[test]
fn an_older_windows_tells_less_and_never_something_wrong() {
    let procs = [made(std::process::id().into(), &[(1, 5, false)])];
    for (size, has) in [
        (extra::SIZE, Extra::All),
        (0xE0, Extra::FirstPart),
        (extra::FIRST_PART, Extra::FirstPart),
        (extra::FIRST_PART - 8, Extra::None),
        (0, Extra::None),
    ] {
        for kind in [Kind::Plain, Kind::Extended] {
            let bytes = list(&procs, kind, size);
            let block = Block::written_at(ADDRESS, &bytes);
            assert_eq!(extra_of(block, kind, std::process::id()), Some(has));
            let mut reader = reader(has);
            reader.kind = kind;
            let procs = read_made(&mut reader, [&bytes, &[]], 5).unwrap();
            let row = &procs.rows[0];
            assert_eq!(row.disk.value().is_some(), has != Extra::None);
            assert_eq!(row.job.value().is_some(), has == Extra::All);
            assert_eq!(procs.last_number.is_some(), has == Extra::All);
        }
    }
}

#[test]
fn the_busiest_thread_is_found_by_its_own_number_and_time() {
    const SECOND: u64 = 10_000_000;
    let mut reader = reader(Extra::All);
    let first = list(
        &[
            made(8, &[(1, 100 * SECOND, false), (2, 50 * SECOND, false)]),
            made(12, &[(3, SECOND, false)]),
        ],
        Kind::Plain,
        extra::SIZE,
    );
    let newer = [
        // The old thread did little, thread 2 worked, and a new one worked more.
        made(
            8,
            &[
                (9, 9 * SECOND / 10, false),
                (1, 100 * SECOND + 1, false),
                (2, 50 * SECOND + SECOND / 2, false),
            ],
        ),
        // So little that its threads are not compared.
        made(12, &[(3, SECOND + 7, false)]),
        made(16, &[(5, SECOND, false), (6, SECOND / 2, false)]),
    ];
    let second = list(&newer, Kind::Plain, extra::SIZE);
    read_made(&mut reader, [&first, &[]], 1_000).unwrap();
    let procs = read_made(&mut reader, [&second, &first], 2_000).unwrap();
    assert_eq!(procs.threads_since, Some(Mono(1_000)));
    let busiest: Vec<_> = procs.rows.iter().map(|row| row.busiest_thread).collect();
    let expected = [9 * SECOND / 10, 7, SECOND].map(|time| Some(Ticks(time)));
    assert_eq!(busiest, expected);

    // A list that makes no sense: the next one starts anew.
    assert_eq!(
        read_made(&mut reader, [&second[..300], &second], 3_000),
        Err(Why::SourceFailed)
    );
    let procs = read_made(&mut reader, [&second, &[]], 4_000).unwrap();
    assert!(procs.rows.iter().all(|row| row.busiest_thread.is_none()));
}

#[test]
fn a_number_that_is_used_again_is_another_process() {
    let mut reader = reader(Extra::All);
    let old = list(&[made(8, &[(1, 90, false)])], Kind::Plain, extra::SIZE);
    let mut young = made(8, &[(1, 5, false)]);
    young.created = 2_000;
    young.name = "other.exe";
    let new = list(&[young], Kind::Plain, extra::SIZE);
    read_made(&mut reader, [&old, &[]], 1_000).unwrap();
    let procs = read_made(&mut reader, [&new, &old], 1_001).unwrap();
    assert_eq!(&*procs.rows[0].name, "other.exe");
    assert_eq!(procs.rows[0].busiest_thread, Some(Ticks(5)));
}

proptest! {
    /// Whatever is in the list, it is read without a fault and comes to an end.
    #[test]
    fn a_broken_list_does_no_harm(
        changes in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..40),
        cut in any::<prop::sample::Index>(),
        extended in any::<bool>(),
    ) {
        let kind = if extended { Kind::Extended } else { Kind::Plain };
        let procs = [
            made(0, &[(0, 1, false)]),
            made(4, &[(1, 1, false), (2, 2, false)]),
            made(100, &[(3, 9_000_000, true)]),
            made(104, &[]),
        ];
        let good = list(&procs, kind, extra::SIZE);
        let mut bad = good.clone();
        for (place, value) in changes {
            let place = place.index(bad.len());
            bad[place] = value;
        }
        bad.truncate(cut.index(good.len() * 2));
        for lists in [[&good, &bad], [&bad, &good]] {
            let mut reader = reader(Extra::All);
            reader.kind = kind;
            let _ = black_box(read_made(&mut reader, [lists[1], &[]], 1_000));
            let _ = black_box(read_made(&mut reader, [lists[0], lists[1]], 2_000));
        }
    }
}

#[test]
fn this_pc_is_read_right() {
    let mut reader = ProcessList::default();
    let first = reader.read(Clock::Windows.now()).unwrap();
    let own = own_process().unwrap();
    let find = |procs: &RawProcs| procs.rows.iter().find(|row| row.id == own).cloned();
    let before = find(&first).unwrap();
    assert!(before.name.ends_with(".exe"), "{}", before.name);
    assert!(first.idle_cycles > 0);
    assert!(
        first
            .rows
            .iter()
            .any(|row| row.name.eq_ignore_ascii_case("services.exe"))
    );
    assert!(
        first
            .rows
            .iter()
            .all(|row| row.id.pid != 0 && !row.name.is_empty())
    );

    // Another function of Windows says the same about this process.
    let process = Process::open(own.pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
    let mut handles = 0;
    // SAFETY: the process is open, and Windows writes one number.
    unsafe { GetProcessHandleCount(process.raw(), &mut handles) }.unwrap();
    // Other tests run at the same time.
    assert!(
        before.handles.abs_diff(handles) < 200,
        "{} {handles}",
        before.handles
    );
    assert!(before.ws_private <= before.ws && before.ws <= before.ws_peak);
    assert!(before.commit > 0 && before.threads > 0 && before.base_priority >= 4);

    // One thread that never rests.
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_millis(600) {
        black_box(0);
    }
    let second = reader.read(Clock::Windows.now()).unwrap();
    assert!(second.threads_since.is_some());
    let after = find(&second).unwrap();
    let busiest = after.busiest_thread.unwrap().0;
    let all = after.user.0 + after.kernel.0 - before.user.0 - before.kernel.0;
    assert!(busiest <= all, "{busiest} of {all}");
    assert!(busiest > 1_500_000, "{busiest}");
    assert!(after.cycles > before.cycles);

    let running = running(Clock::Windows.now()).unwrap();
    assert!(running.contains(&own));
    assert!(running.iter().all(|id| id.pid != 0));
}
