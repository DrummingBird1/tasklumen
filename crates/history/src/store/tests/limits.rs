//! What the store does when it does not get what it needs: room, a drive of its own, the file for
//! itself, or a clock that is right.

use super::{
    super::writer::{Order, Writer},
    pc::Load,
    *,
};
use crate::{
    platform::beside,
    schema::{STEPS, open_to_read},
};

fn minutes_in_file(bench: &Bench) -> usize {
    bench.reader().minutes(bench.last(DAY)).len()
}

#[test]
fn a_full_drive_stops_only_the_file() {
    let mut bench = Bench::in_memory(Pc::new(START));
    bench.pc.cpu = Some(0.5);
    // The thread of the file is the one of this test, so that it can change the room.
    let mut writer = Writer::new(bench.store.0.shared.clone(), bench.limits);
    let (answer, _result) = mpsc::channel();
    writer.obey(Order::Attach {
        file: bench.file(),
        may_migrate: false,
        answer,
    });
    let pass = |bench: &mut Bench, writer: &mut Writer, minutes| {
        for _ in 0..minutes {
            bench.record(MINUTE);
            writer.tick();
        }
    };
    pass(&mut bench, &mut writer, 10);
    assert!(bench.is_in_use());

    for is_noticed_before in [true, false] {
        let before = minutes_in_file(&bench);
        let all = bench.store.minutes(bench.last(DAY)).len();
        assert_eq!(before, all);
        if is_noticed_before {
            writer.limits.least_free = u64::MAX;
        } else {
            // SQLite finds that there is no more room in the middle of a transaction.
            let db = &writer.file.as_ref().unwrap().db;
            let pages: i64 = db.pragma_query_one(None, "page_count").unwrap();
            db.pragma_update(None, "max_page_count", pages).unwrap();
            // The pages that are there already last for a while.
            while bench.is_in_use() {
                pass(&mut bench, &mut writer, 1);
            }
        }
        pass(&mut bench, &mut writer, 5);
        assert_eq!(bench.store.status().file, FileState::DiskFull);
        assert!(minutes_in_file(&bench) < bench.store.minutes(bench.last(DAY)).len() - 3);

        writer.limits.least_free = 0;
        let db = &writer.file.as_ref().unwrap().db;
        db.pragma_update(None, "max_page_count", 1_000_000).unwrap();
        pass(&mut bench, &mut writer, 11);
        assert!(bench.is_in_use());
        bench.compare(0);
    }
}

#[test]
fn only_one_process_writes_a_file() {
    let mut first = Bench::new();
    first.record(5 * MINUTE);
    let mut second = Bench::in_memory(Pc::new(START + 7 * MINUTE));
    second.pc.cpu = Some(0.5);
    let result = second.store.attach(&first.file(), false);
    assert!(matches!(result, Err(StoreError::Failed(_))), "{result:?}");
    assert_eq!(
        second.store.status().file,
        FileState::Failed(result.unwrap_err())
    );
    second.record(3 * MINUTE);
    assert_eq!(second.store.minutes(second.last(HOUR)).len(), 3);
    // Whoever only reads is never in the way.
    assert_eq!(first.reader().minutes(first.last(HOUR)).len(), 5);

    assert!(first.store.close(LONG));
    second.record(8 * MINUTE);
    assert!(second.is_in_use());
    let both = first.reader().minutes(second.last(HOUR));
    assert_eq!(both.len(), 5 + 3 + 8);
}

#[test]
fn a_reader_that_never_ends_does_not_stop_the_writer() {
    let mut bench = Bench::new();
    bench.pc.apps = (0..30)
        .map(|app| Load::new(&format!("{app}.exe"), app as f32 / 1000.))
        .collect();
    bench.record(10 * MINUTE);
    bench.save();
    let reader = open_to_read(&bench.file(), STEPS).unwrap();
    let reading = reader.unchecked_transaction().unwrap();
    let count = || {
        let count = "SELECT count(*) FROM sys_1m";
        reading.query_row(count, (), |row| row.get::<_, i64>(0))
    };
    assert_eq!(count(), Ok(10));
    for minute in 1..=5 {
        bench.record(MINUTE);
        bench.save();
        assert_eq!(minutes_in_file(&bench), 10 + minute);
    }
    let log = beside(&bench.file(), "-wal").metadata().unwrap().len();
    println!("five minutes of a log that cannot be emptied: {log} bytes");
    assert!(log <= 16 << 20, "{log}");
    assert_eq!(count(), Ok(10));
    drop(reading);
    bench.compare(0);
}

#[test]
fn a_drive_on_the_network_gets_no_file() {
    let mut bench = Bench::in_memory(Pc::new(START));
    let file = Path::new(r"\\localhost\C$\history.db");
    assert_eq!(bench.store.attach(file, false), Err(StoreError::OnNetwork));
    bench.record(12 * MINUTE);
    let file = bench.store.status().file;
    assert_eq!(file, FileState::Failed(StoreError::OnNetwork));
    assert_eq!(bench.store.minutes(bench.last(HOUR)).len(), 12);
}

#[test]
fn a_file_that_cannot_be_made_is_tried_again() {
    let mut bench = Bench::in_memory(Pc::new(START));
    let in_the_way = bench.folder.path().join("folder");
    fs::write(&in_the_way, "").unwrap();
    let file = in_the_way.join("history.db");
    let result = bench.store.attach(&file, false);
    assert!(matches!(result, Err(StoreError::Failed(_))), "{result:?}");
    // Nobody may read the name of the user in the settings or in a log.
    let folder = bench.folder.path().to_str().unwrap();
    assert!(!format!("{result:?} {:?}", bench.store).contains(folder));
    bench.record(5 * MINUTE);
    fs::remove_file(&in_the_way).unwrap();
    bench.record(6 * MINUTE);
    assert!(bench.is_in_use());
    assert!(
        SqliteReader::open(&file)
            .unwrap()
            .minutes(bench.last(HOUR))
            .len()
            >= 10
    );
}

#[test]
fn a_clock_that_is_wrong_for_hours_deletes_nothing() {
    const YEARS: i64 = 730 * DAY;
    let mut bench = Bench::new();
    bench.pc.cpu = Some(0.5);
    bench.record(2 * HOUR);
    let right = bench.last(2 * HOUR);
    bench.pc.unix_ms += YEARS * 1000;
    bench.record(3 * HOUR);
    let wrong = bench.last(3 * HOUR);
    assert!(bench.reader().minutes(wrong).len() > 175);
    assert_eq!(bench.reader().minutes(right).len(), 120);
    bench.pc.unix_ms -= YEARS * 1000;
    bench.record(2 * HOUR);
    bench.save();
    assert_eq!(bench.reader().minutes(wrong).len(), 0);
    assert_eq!(bench.reader().minutes(right).len(), 120);
    assert_eq!(bench.reader().recorded_until(), Some(bench.now()));
    assert!(bench.is_in_use());

    // Before this program was made there is nothing to record. The memory goes on.
    bench.pc.unix_ms -= 10 * YEARS * 1000;
    bench.record(10 * MINUTE);
    bench.save();
    assert!(bench.reader().minutes(bench.last(HOUR)).is_empty());
    assert!(bench.store.minutes(bench.last(HOUR)).len() >= 9);
}
