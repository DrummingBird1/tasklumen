//! The program or the PC stops in the middle of something.

use super::{pc::Load, *};
use crate::{
    platform::beside,
    schema::{STEPS, open_to_read},
};
use std::{
    io::{BufRead, BufReader},
    process::Stdio,
};

fn busy(bench: &mut Bench) {
    bench.pc.cpu = Some(0.5);
    let apps = (0..20).map(|app| Load::new(&format!("{app}.exe"), app as f32 / 1000.));
    bench.pc.apps = apps.collect();
}

#[test]
#[ignore = "another test starts it and ends it in the middle"]
fn writes_until_somebody_ends_it() {
    let Some(folder) = env::var_os(FOLDER) else {
        return;
    };
    let file = Path::new(&folder).join("history.db");
    // It goes on some minutes after the last one, so the rows of old and new buckets mix.
    let before = SqliteReader::open(&file).ok();
    let before = before.and_then(|reader| reader.recorded_until());
    let mut bench = Bench::in_memory(Pc::new(before.map_or(START, |before| before + 100)));
    busy(&mut bench);
    bench.store.attach(&file, false).unwrap();
    println!("\nsaved {}", before.unwrap_or(0));
    loop {
        bench.record(MINUTE);
        bench.save();
        println!("saved {}", bench.now());
    }
}

/// Ends a process so many times, each time at another moment.
fn end_it(times: u32) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("history.db");
    let mut dice = Dice(4);
    let mut minutes = 0;
    for time in 0..times {
        let mut process = alone("crash::writes_until_somebody_ends_it", folder.path());
        let mut process = process.stdout(Stdio::piped()).spawn().unwrap();
        let output = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut saved = output.filter_map(|line| {
            let second = line.unwrap().strip_prefix("saved ")?.parse::<i64>();
            second.ok()
        });
        let mut first = saved.next().unwrap();
        if time % 2 == 1 {
            // On a busy PC it could otherwise end every time before there is anything new.
            first = saved.next().unwrap();
        }
        std::thread::sleep(Duration::from_micros(dice.between(0, 150_000) as u64));
        process.kill().unwrap();
        process.wait().unwrap();
        let last = saved.last().unwrap_or(first);

        assert!(!folder.path().join("history.db-lock").exists());
        let reader = SqliteReader::open(&file).unwrap();
        let until = reader.recorded_until().unwrap_or(0);
        assert!(until >= last, "{time}: {until} and not {last}");
        let db = open_to_read(&file, STEPS).unwrap();
        let check: String = db
            .query_row("PRAGMA integrity_check", (), |row| row.get(0))
            .unwrap();
        assert_eq!(check, "ok", "{time}");
        let always = TimeRange {
            start: START,
            end: until + 1,
        };
        let now = reader.minutes(always);
        assert!(now.len() >= minutes, "{time}");
        minutes = now.len();
        let cpu = |minute: &Bucket| minute.get(Metric::Cpu) == Some(0.5);
        assert!(now.iter().all(cpu), "{time}");
    }
    // After all of that the next start finds nothing wrong.
    let bench = Bench::in_memory(Pc::new(START + 30 * DAY));
    bench.store.attach(&file, false).unwrap();
    assert!(bench.is_in_use());
    println!("{minutes} minutes after {times} times");
    assert!(minutes >= times as usize / 2);
}

#[test]
fn a_crash_costs_only_what_was_not_saved() {
    end_it(12);
}

#[test]
#[ignore = "takes minutes"]
fn two_hundred_crashes() {
    end_it(200);
}

#[test]
fn a_log_that_lost_its_end_loses_only_the_newest_minutes() {
    let mut bench = Bench::new();
    busy(&mut bench);
    bench.record(20 * MINUTE);
    bench.save();
    let file = fs::read(bench.file()).unwrap();
    let log = fs::read(beside(&bench.file(), "-wal")).unwrap();
    let mut dice = Dice(5);
    let mut counts = Vec::new();
    for round in 0..40 {
        // The end is missing, or something else is written there.
        let length = log.len() * round / 40 + dice.between(0, 4096) as usize;
        let length = length.min(log.len());
        let mut cut = log[..length].to_vec();
        if round % 2 == 0 {
            cut.resize_with(log.len(), || dice.next() as u8);
        }
        let after = Bench::with_file(&file, bench.now() + 60);
        fs::write(beside(&after.file(), "-wal"), cut).unwrap();
        after.attach().unwrap();
        assert!(after.is_in_use(), "{round}: {:?}", after.store.status());
        let minutes = after.store.minutes(after.last(DAY));
        let is_right = |minute: &Bucket| minute.get(Metric::Cpu) == Some(0.5);
        assert!(minutes.iter().all(is_right), "{round}");
        let totals = after.store.app_totals(after.last(DAY));
        assert_eq!(totals.is_empty(), minutes.is_empty(), "{round}");
        counts.push(minutes.len());
    }
    assert!(counts.is_sorted(), "{counts:?}");
    assert!(counts[0] == 0 && counts[39] >= 18, "{counts:?}");
}
