//! Files that are broken, too new or too old.

use super::{pc::Load, *};
use crate::{platform::beside, schema::STEPS};
use rusqlite::Connection;

/// The minutes in [`hour`].
const MINUTES: usize = 60;

/// A file with an hour in it. `crashed`: it says that the program did not close it.
fn hour(crashed: bool) -> Vec<u8> {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    bench.pc.apps = (1..=6)
        .map(|app| Load::new(&format!("{app}.exe"), app as f32 / 50.))
        .collect();
    bench.record(MINUTES as i64 * MINUTE);
    assert!(bench.store.close(LONG));
    assert_eq!(bench.files(), ["history.db"]);
    if crashed {
        let db = Connection::open(bench.file()).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode = DELETE;
             UPDATE meta SET v = 0 WHERE k = 'clean_exit';",
        )
        .unwrap();
    }
    fs::read(bench.file()).unwrap()
}

/// After the next start. Returns how many minutes of the hour are left.
#[track_caller]
fn use_it(bench: &mut Bench, what: &str) -> usize {
    let before = bench.now();
    bench.pc.cpu = Some(0.25);
    bench.record(3 * MINUTE);
    // The first question can be what finds a damage. Then the thread repairs it.
    bench.store.minutes(bench.last(DAY));
    bench.save();
    assert_eq!(bench.store.status().file, FileState::InUse, "{what}");
    if bench.store.status().replaced.is_some() {
        let db = Connection::open(bench.file()).unwrap();
        let check: String = db
            .query_row("PRAGMA integrity_check", (), |row| row.get(0))
            .unwrap();
        assert_eq!(check, "ok", "{what}");
    }
    let (minutes, read) = (
        bench.store.minutes(bench.last(DAY)),
        bench.reader().minutes(bench.last(DAY)),
    );
    let times = |minutes: &[Bucket]| minutes.iter().map(|one| one.t).collect::<Vec<_>>();
    assert_eq!(times(&minutes), times(&read), "{what}");
    let (old, new): (Vec<_>, Vec<_>) = minutes.iter().partition(|minute| minute.t < before);
    let cpu = |minutes: &[&Bucket], value| {
        let mut all = minutes.iter().filter_map(|minute| minute.get(Metric::Cpu));
        all.all(|cpu| cpu == value)
    };
    assert!(cpu(&old, 0.5) && cpu(&new, 0.25), "{what}");
    assert!(new.len() >= 2, "{what}");
    old.len()
}

#[test]
fn every_page_can_be_lost() {
    for crashed in [true, false] {
        let good = hour(crashed);
        let pages = good.len() / 4096;
        let (mut replaced, mut saved, mut vital) = (0, 0, Vec::new());
        for page in 0..pages {
            let mut bytes = good.clone();
            bytes[page * 4096..][..4096].fill(0);
            let mut bench = Bench::with_file(&bytes, START + HOUR + 60);
            let what = format!("page {page}, crashed: {crashed}");
            assert_eq!(bench.attach(), Ok(()), "{what}");
            let left = use_it(&mut bench, &what);
            if left < MINUTES / 2 {
                vital.push(page);
            }
            match bench.store.status().replaced {
                Some(time) => {
                    let bad = format!("history.bad-{time}.db");
                    assert!(bench.files().contains(&bad), "{what}");
                    (replaced, saved) = (replaced + 1, saved + left);
                }
                None => assert_eq!(left, MINUTES, "{what}"),
            }
        }
        // Without a reason to look at every page, some of them are not missed at once.
        let least = if crashed { pages * 3 / 4 } else { 5 };
        assert!(replaced >= least, "{replaced} of {pages}");
        assert!(
            saved >= replaced * MINUTES * 9 / 10,
            "{saved} of {replaced}"
        );
        // The header, the definition of the table with the minutes, and the page that says where
        // its other pages are.
        assert!(vital.len() <= 3, "{vital:?}");
    }
}
#[test]
fn a_file_can_be_cut_anywhere() {
    let good = hour(true);
    for length in [
        0,
        1,
        50,
        100,
        4095,
        4096,
        3 * 4096,
        good.len() / 2 + 7,
        good.len() - 4096,
    ] {
        let mut bench = Bench::with_file(&good[..length], START + HOUR + 60);
        let what = format!("{length} of {}", good.len());
        assert_eq!(bench.attach(), Ok(()), "{what}");
        let left = use_it(&mut bench, &what);
        // An empty file is not a damage.
        assert_eq!(
            bench.store.status().replaced.is_some(),
            length > 0,
            "{what}"
        );
        assert!(
            left == MINUTES || length < good.len() - 4096,
            "{what}: {left}"
        );
    }
}

#[test]
fn random_bytes_never_stop_the_program() {
    let good = hour(true);
    let mut dice = Dice(3);
    for round in 0..150 {
        let mut bytes = good.clone();
        for _ in 0..dice.between(1, 60) {
            // Half of them in the first pages, where the most important things stand.
            let end = if dice.next().is_multiple_of(2) {
                bytes.len()
            } else {
                8192
            };
            let place = dice.between(0, end as i64) as usize;
            bytes[place] = dice.next() as u8;
        }
        let mut bench = Bench::with_file(&bytes, START + HOUR + 60);
        // It can look like a file of another program, or of a newer version.
        let is_open = bench.attach().is_ok();
        bench.record(3 * MINUTE);
        bench.save();
        assert!(
            bench.store.minutes(bench.last(3 * MINUTE)).len() >= 2,
            "{round}"
        );
        let range = bench.last(DAY);
        bench.store.top_apps(range, Resource::Cpu, 10);
        bench.store.app_totals(range);
        bench.store.series(Metric::Cpu, range, 500);
        bench.store.gaps(range);
        bench.record(2 * MINUTE);
        bench.save();
        if is_open {
            let file = bench.store.status().file;
            assert!(
                matches!(file, FileState::InUse | FileState::Unreliable),
                "{round}: {file:?}"
            );
        }
    }
}

#[test]
fn a_damage_that_is_found_later_is_repaired_too() {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    bench.pc.apps = vec![Load::new("a.exe", 0.2)];
    bench.record(HOUR);
    assert!(bench.store.close(LONG));
    bench.record(MINUTE);
    bench.attach().unwrap();
    bench.record(90);
    // Everything after the first page is gone, while the file is open.
    let mut bytes = fs::read(bench.file()).unwrap();
    bytes[4096..].fill(0x55);
    fs::write(bench.file(), bytes).unwrap();
    assert!(bench.store.app_totals(bench.last(DAY)).len() <= 1);
    bench.wait_until(|status| status.replaced.is_some());
    bench.record(MINUTE);
    bench.save();
    assert_eq!(bench.store.status().file, FileState::InUse);
    // What was not in the file yet is in the new one.
    let minutes = bench.reader().minutes(bench.last(DAY));
    assert!(minutes.len() >= 2, "{minutes:?}");

    // The second time on the same day.
    bench.record(MINUTE);
    assert!(bench.store.close(LONG));
    fs::write(bench.file(), "no database".repeat(1000)).unwrap();
    assert_eq!(bench.attach(), Err(StoreError::Damaged));
    assert_eq!(bench.store.status().file, FileState::Unreliable);
    bench.record(20 * MINUTE);
    assert_eq!(bench.store.status().file, FileState::Unreliable);
    assert!(bench.store.minutes(bench.last(20 * MINUTE)).len() >= 19);
    let bad = |bench: &Bench| {
        let files = bench.files().into_iter();
        let bad = files.filter(|name| name.contains(".bad-") && name.ends_with(".db"));
        bad.collect::<Vec<_>>()
    };
    let first = bad(&bench);
    assert_eq!(first.len(), 1);

    // After a day it can be a new problem. Of the old files only the newest stays, and only for a
    // week.
    bench.restart(|pc| pc.wait(DAY as u64 * 1000));
    assert_eq!(bad(&bench).len(), 1);
    assert_ne!(bad(&bench), first);
    bench.restart(|pc| pc.wait(6 * DAY as u64 * 1000));
    bench.pc.wait(DAY as u64 * 1000);
    bench.record(10);
    bench.pc.wait(DAY as u64 * 1000);
    bench.record(2 * MINUTE);
    assert_eq!(bad(&bench), [""; 0]);
    bench.store.delete_all(LONG);
}

#[test]
fn a_deletion_also_takes_the_damaged_file() {
    let mut bytes = hour(true);
    let end = bytes.len();
    bytes[end / 2..].fill(0);
    let mut bench = Bench::with_file(&bytes, START + HOUR + 60);
    bench.attach().unwrap();
    assert_eq!(bench.files().len(), 5, "{:?}", bench.files());
    assert!(!bench.files_with("1.exe").is_empty());
    assert!(bench.store.delete_all(LONG));
    assert_eq!(bench.files_with("1.exe"), [""; 0]);
    assert_eq!(bench.files().len(), 4, "{:?}", bench.files());
    bench.record(2 * MINUTE);
    bench.save();
    assert_eq!(bench.reader().minutes(bench.last(DAY)).len(), 2);
}

#[test]
fn a_file_without_its_log_is_only_older() {
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    bench.record(30 * MINUTE);
    bench.save();
    let reader = bench.reader();
    bench.store.delete(bench.last(0), LONG);
    bench.record(5 * MINUTE);
    bench.save();
    drop(reader);
    assert!(beside(&bench.file(), "-wal").exists());
    let older = fs::read(bench.file()).unwrap();
    let mut bench = Bench::with_file(&older, bench.now() + 60);
    bench.attach().unwrap();
    assert_eq!(bench.store.status().replaced, None);
    assert_eq!(use_it(&mut bench, "without its log"), 30);
}

#[test]
fn another_version_is_not_touched_without_permission() {
    let file_of = |version: i64| {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        fs::write(&file, hour(false)).unwrap();
        let db = Connection::open(&file).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        db.execute_batch("PRAGMA journal_mode = DELETE;").unwrap();
        drop(db);
        fs::read(&file).unwrap()
    };
    let newer = file_of(2);
    let mut bench = Bench::with_file(&newer, START + HOUR + 60);
    for may_migrate in [false, true] {
        let result = bench.store.attach(&bench.file(), may_migrate);
        assert_eq!(result, Err(StoreError::Newer));
    }
    assert_eq!(
        bench.store.status().file,
        FileState::Failed(StoreError::Newer)
    );
    bench.record(20 * MINUTE);
    assert_eq!(bench.store.minutes(bench.last(DAY)).len(), 20);
    assert_eq!(
        SqliteReader::open(&bench.file()).err(),
        Some(StoreError::Newer)
    );
    assert!(bench.store.close(LONG));
    assert!(fs::read(bench.file()).unwrap() == newer);
    assert_eq!(bench.files(), ["history.db"]);

    const NEXT: &str = "CREATE TABLE next (x INTEGER) STRICT;
                        INSERT INTO next SELECT count(*) FROM sys_1m;";
    const TWO_STEPS: [&str; 2] = [STEPS[0], NEXT];
    let older = file_of(1);
    let mut bench = Bench::with_file(&older, START + HOUR + 60);
    bench.limits.steps = &TWO_STEPS;
    bench.store = SqliteStore::with_limits(FACTS, bench.limits);
    bench.first_look();
    assert_eq!(bench.attach(), Err(StoreError::Older));
    bench.pc.cpu = Some(0.25);
    bench.record(5 * MINUTE);
    assert!(fs::read(bench.file()).unwrap() == older);
    assert_eq!(bench.files(), ["history.db"]);
    // Now this version stays. What it recorded meanwhile is not lost.
    bench.store.attach(&bench.file(), true).unwrap();
    bench.save();
    let db = Connection::open(bench.file()).unwrap();
    let count = |rows: &str| db.query_row(rows, (), |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(count("PRAGMA user_version"), 2);
    assert_eq!(count("SELECT x FROM next"), MINUTES as i64);
    assert_eq!(count("SELECT count(*) FROM sys_1m"), MINUTES as i64 + 5);
}
