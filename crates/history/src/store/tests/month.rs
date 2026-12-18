//! Thirty days of data: how large the file is, how much is written, and how long the questions of
//! the pages take. With `--nocapture` the tests print what they measured.

use super::{pc::Load, *};
use crate::{
    names::{AppFacts, AppIds, SECONDS_OF_DAY},
    records,
    rows::{self, AppRow, Part, TABLES, Tier},
    schema::{self, STEPS},
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use tasklumen_core::{
    history::TIERS,
    model::{AppKind, Ratio},
    rules::{Arg, ArgName, Args, RuleId, VariantId},
};

/// The file was written up to here.
const END: i64 = START + 30 * DAY;

/// So many apps ran at some time, and so many of them on every day.
const APPS: i64 = 200;
const APPS_OF_A_DAY: i64 = 150;

/// This one ran only in the first hour of the thirty days.
const ONCE: &str = "once.exe";

fn app(number: i64) -> String {
    format!("app{:03}.exe", number % APPS)
}

fn row(name: &str, dice: &mut Dice) -> AppRow {
    let (kind, publisher) = match name {
        "" => (AppKind::Others, None),
        _ => (AppKind::App, Some("A Company That Makes Programs".into())),
    };
    let key = AppKey::of_program(None, name);
    let mut row = Part::app_row(key, name.into(), publisher, kind);
    for column in Part::APP_COLUMNS {
        row.set(*column, column.value_of(dice.between(0, 10_001)));
    }
    row
}

/// A bucket in which every value was measured.
fn bucket(step_s: u32, t: i64, apps: usize, dice: &mut Dice) -> Part {
    let mut part = Part::new(step_s, t);
    part.cov_ms = step_s * 1000;
    for column in Part::COLUMNS {
        part.set(*column, column.value_of(dice.between(0, 10_001)));
    }
    if apps > 0 {
        part.apps_cov_ms = part.cov_ms;
        let first = dice.between(0, APPS);
        // No app comes twice, because 7 does not divide their number.
        let mut names: Vec<_> = (0..apps as i64)
            .map(|place| app(first + 7 * place))
            .collect();
        names.push(String::new());
        if t < END - 30 * DAY + HOUR {
            names[0] = ONCE.into();
        }
        part.apps = names.iter().map(|name| row(name, dice)).collect();
    }
    part
}

/// The content of a file after thirty days in which the PC never rested.
fn month() -> &'static [u8] {
    static MONTH: OnceLock<Vec<u8>> = OnceLock::new();
    MONTH.get_or_init(|| {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history.db");
        let db = schema::open_to_write(&file, false, STEPS).unwrap();
        fill(&db).unwrap();
        db.close().unwrap();
        fs::read(&file).unwrap()
    })
}

fn fill(db: &Connection) -> Sql<()> {
    let mut dice = Dice(6);
    let mut ids = AppIds::default();
    let change = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    for tables in &TABLES {
        let tier = TIERS.iter().find(|tier| tier.step_s == tables.step_s);
        let (kept_s, apps) = tier.map(|tier| (tier.kept_s, tier.apps)).unwrap();
        let mut rows = Tier::new(&change, tables)?;
        for t in (END - i64::from(kept_s)..END).step_by(tables.step_s as usize) {
            let part = bucket(tables.step_s, t, apps, &mut dice);
            rows.write(&part, |app| ids.id(&change, app, t))?;
        }
    }
    for minute in (END - HOUR..END).step_by(60) {
        let seconds = minute..minute + MINUTE;
        let seconds: Vec<_> = seconds.map(|t| bucket(1, t, 0, &mut dice)).collect();
        rows::write_seconds(&change, minute, &seconds.iter().collect::<Vec<_>>())?;
    }

    let first_day = (END - 30 * DAY).div_euclid(SECONDS_OF_DAY) * SECONDS_OF_DAY;
    for start in (first_day..END).step_by(DAY as usize) {
        for number in 0..APPS_OF_A_DAY {
            let name = app(start / DAY + number);
            let facts = AppFacts::of_row(&row(&name, &mut dice));
            let id = ids.id(&change, facts.clone(), start)?;
            let facts = facts.unwrap();
            let total = AppTotal {
                key: facts.key,
                name: facts.name,
                kind: AppKind::App,
                publisher: facts.publisher,
                cov_s: 80_000,
                cpu_ms: dice.between(0, 9_000_000) as u64,
                io: dice.between(0, 1 << 40) as u64,
                net: None,
            };
            records::add_day(&change, start, id, &total)?;
        }
        for hour in 0..20 {
            let t_start = start + hour * HOUR;
            let verdict = StoredVerdict {
                t_start,
                t_end: Some(t_start + 700),
                rule: Some(RuleId::R02),
                variant: VariantId::CpuNamed,
                app: None,
                args: Args::from([(ArgName::Share, Arg::Share(Ratio::try_from(0.7).unwrap()))]),
                score: 50.,
                user: None,
            };
            let id = ids.id(
                &change,
                AppFacts::of_row(&row(&app(hour), &mut dice)),
                t_start,
            )?;
            records::write_verdict(&change, (start / HOUR) + hour, Some(id), &verdict)?;
        }
        for half in [0, DAY / 2] {
            change.execute(
                "INSERT INTO session (t_start, t_end, os_build, ram_mib, cpus)
                 VALUES (?1, ?2, 26100, 16384, 4)",
                (start + half, start + half + DAY / 2 - 60),
            )?;
        }
    }
    change.commit()
}

fn number(db: &Connection, question: &str) -> i64 {
    db.query_row(question, (), |row| row.get(0)).unwrap()
}

/// What the file takes after the program ended.
fn size(bench: &Bench) -> u64 {
    bench.file().metadata().unwrap().len()
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

/// What this process has written since its start.
#[cfg(windows)]
fn written() -> u64 {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters};
    let mut counters = Default::default();
    // SAFETY: the handle of the own process is always valid, and the counters live longer than the
    // call.
    unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut counters) }.unwrap();
    counters.WriteTransferCount
}

#[cfg(not(windows))]
fn written() -> u64 {
    0
}

/// Forty apps that do something else every minute.
fn work(pc: &mut Pc, dice: &mut Dice) {
    if pc.apps.is_empty() {
        pc.apps = (0..40).map(|number| Load::new(&app(number), 0.)).collect();
    }
    pc.cpu = Some(dice.share());
    pc.low = Some(dice.share());
    pc.disk = (
        dice.share(),
        dice.share() * 30.,
        dice.between(1, 900) as f32,
    );
    for app in &mut pc.apps {
        app.cpu = dice.share() / 40.;
        app.io = dice.between(0, 9_000_000) as f32;
        app.memory = dice.between(1 << 20, 1 << 30) as u64;
    }
}

#[test]
#[ignore = "another test starts it in a process of its own"]
fn what_thirty_days_cost() {
    if env::var_os(FOLDER).is_none() {
        return;
    }
    let mut dice = Dice(8);
    let mut bench = Bench::with_file(month(), END);
    println!("\nthe file: {:.1} MB", megabytes(size(&bench)));
    assert!(size(&bench) <= 25_000_000);
    let start = Instant::now();
    bench.attach().unwrap();
    println!("opened, with a look at every page: {:.0?}", start.elapsed());

    const HOURS: i64 = 3;
    for (is_open, sweep_ms, most) in [(true, 1000, 130.), (false, 10_000, 65.)] {
        bench.store.set_window_open(is_open);
        bench.pc.sweep_ms = sweep_ms;
        let mut minutes = |bench: &mut Bench, count| {
            for _ in 0..count {
                work(&mut bench.pc, &mut dice);
                bench.record(MINUTE);
            }
        };
        minutes(&mut bench, 70);
        let before = written();
        minutes(&mut bench, HOURS * 60);
        let per_hour = megabytes(written() - before) / HOURS as f64;
        println!(
            "written with a window: {is_open}: {per_hour:.2} MB an hour, {:.0} MB a day",
            per_hour * 24.
        );
        assert!(per_hour * 24. <= most);
    }

    // Nobody waits for the thread here, so it writes while the frames come in.
    bench.store.set_window_open(true);
    let mut pushes = Vec::new();
    for _ in 0..60 {
        work(&mut bench.pc, &mut dice);
        for _ in 0..60 {
            let snapshot = bench.pc.after(1000);
            let start = Instant::now();
            bench.store.push(&Frame::from(&snapshot), &bench.verdict);
            pushes.push(start.elapsed());
        }
    }
    pushes.sort();
    println!(
        "taking a frame with 40 apps: {:.0?}, at most {:.0?}",
        pushes[pushes.len() / 2],
        pushes[pushes.len() - 1]
    );
    bench.save();
    assert!(bench.is_in_use());

    let (hour, day) = (bench.last(HOUR), bench.last(DAY));
    let (week, month) = (bench.last(7 * DAY), bench.last(30 * DAY));
    let busy = AppKey::of_program(None, &app(7));
    ask(
        &bench,
        "the calm page: 60 minutes, gaps, headlines",
        |store| {
            let minutes = store.minutes(hour);
            assert!(minutes.len() >= 59);
            store.verdicts(hour);
            store.runs(hour);
        },
    );
    for (name, range) in [
        ("an hour", hour),
        ("a day", day),
        ("a week", week),
        ("a month", month),
    ] {
        ask(&bench, &format!("processor, {name}"), |store| {
            let points = store.series(Metric::Cpu, range, 600).points;
            assert!(points.iter().filter(|(_, value)| value.is_some()).count() > 250);
        });
        ask(&bench, &format!("one app, {name}"), |store| {
            store.app_series(&busy, Resource::Cpu, range, 600);
        });
        ask(&bench, &format!("the 10 largest apps, {name}"), |store| {
            assert_eq!(store.top_apps(range, Resource::Cpu, 10).len(), 10);
        });
    }
    ask(&bench, "the totals of all apps, a month", |store| {
        assert_eq!(store.app_totals(month).len() as i64, APPS);
    });
    ask(&bench, "all headlines, a month", |store| {
        assert!(store.verdicts(month).len() > 500);
    });
}

/// Asks the running app, and somebody who opens the file only for this.
fn ask(bench: &Bench, name: &str, question: impl Fn(&dyn HistoryRead)) {
    let typical = |question: &dyn Fn()| {
        let mut times = [(); 5].map(|()| {
            let start = Instant::now();
            question();
            start.elapsed()
        });
        times.sort();
        times[2].as_secs_f64() * 1000.
    };
    let app = typical(&|| question(&bench.store));
    let reader = typical(&|| question(&bench.reader()));
    println!("{name}: {app:.1} ms, from outside {reader:.1} ms");
    // That is far more than it takes, because the PC can be busy with something else.
    assert!(app.max(reader) < 2000.);
}

#[test]
fn thirty_days_fit_into_one_file() {
    // Windows counts what a process writes, so nobody else may write in it.
    let folder = tempfile::tempdir().unwrap();
    let mut process = alone("month::what_thirty_days_cost", folder.path());
    let output = process.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    println!("{text}");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    assert!(text.contains("all headlines"));
}

#[test]
fn a_file_that_gets_too_large_loses_its_oldest_days() {
    let mut bench = Bench::with_file(month(), END);
    bench.limits.most_bytes = 12 << 20;
    bench.store = SqliteStore::with_limits(FACTS, bench.limits);
    bench.first_look();
    bench.attach().unwrap();
    assert_eq!(bench.store.recorded_since(), Some(END - 30 * DAY));
    let week = bench.store.minutes(bench.last(6 * DAY)).len();
    bench.record(3 * MINUTE);
    let since = bench.store.recorded_since().unwrap();
    assert!((END - 28 * DAY..END - 10 * DAY).contains(&since));
    // What is finer does not go back as far, so it stays.
    assert_eq!(bench.store.minutes(bench.last(6 * DAY)).len(), week);
    assert!(bench.store.close(LONG));
    assert!(size(&bench) <= 12 << 20, "{}", size(&bench));
}

/// Every table goes back as far as it should, and no further. What is too old is deleted once an
/// hour.
fn check_ages(bench: &Bench, keep_days: i64) {
    let db = Connection::open(bench.file()).unwrap();
    let keep_s = keep_days * DAY;
    for tables in &TABLES {
        let tier = TIERS.iter().find(|tier| tier.step_s == tables.step_s);
        let start = bench.now() - keep_s.min(tier.unwrap().kept_s.into());
        // The first bucket can have a part that is too old.
        let step_s = i64::from(tables.step_s);
        let right = start - HOUR - step_s..=start + step_s;
        for table in [tables.pc, tables.apps] {
            let first = number(&db, &format!("SELECT min(t) FROM {table}"));
            assert!(
                right.contains(&first),
                "{table}: {first} is not in {right:?}"
            );
        }
    }
    let first = number(&db, "SELECT min(t) FROM sys_1s");
    assert!(first >= bench.now() - 2 * HOUR - 2 * MINUTE, "{first}");
    let start = bench.now() - keep_s - HOUR;
    let first = number(&db, "SELECT min(day) FROM app_day");
    assert!(first >= start.div_euclid(DAY), "{first}");
    for table in ["verdict", "session"] {
        let first = number(&db, &format!("SELECT min(t_end) FROM {table}"));
        assert!(first >= start, "{table}: {first}");
    }
}

#[test]
fn nothing_is_kept_longer_than_the_user_wants() {
    let bench = Bench::with_file(month(), END);
    bench.attach().unwrap();
    bench.store.keep_for(1);
    bench.wait();
    check_ages(&bench, 1);
    assert_eq!(bench.files_with(ONCE), [""; 0]);
    assert!(bench.store.close(LONG));
    assert!(size(&bench) < 8_000_000, "{}", size(&bench));
    let db = Connection::open(bench.file()).unwrap();
    assert_eq!(
        number(&db, "SELECT v FROM meta WHERE k = 'retention_days'"),
        1
    );
}

#[test]
fn the_name_of_an_app_goes_with_its_last_row() {
    // The day on which it ran ends in an hour, and thirty days later nothing of it is needed.
    let mut bench = Bench::with_file(month(), END + 15 * HOUR);
    bench.attach().unwrap();
    bench.record(30 * MINUTE);
    assert!(!bench.files_with(ONCE).is_empty());
    bench.record(90 * MINUTE);
    assert_eq!(bench.files_with(ONCE), [""; 0]);
    assert!(!bench.files_with(&app(7)).is_empty());
    check_ages(&bench, 30);
}

#[test]
#[ignore = "takes minutes"]
fn a_month_second_by_second() {
    let mut dice = Dice(9);
    let mut bench = Bench::new();
    let start = Instant::now();
    for hour in 0..31 * 24 {
        // Eight hours a day with a window.
        let is_open = hour % 24 < 8;
        bench.store.set_window_open(is_open);
        bench.pc.sweep_ms = if is_open { 1000 } else { 10_000 };
        for _ in 0..6 {
            work(&mut bench.pc, &mut dice);
            if hour == 0 {
                bench.pc.apps[0] = Load::new(ONCE, 0.5);
            } else if hour == 1 {
                bench.pc.apps.clear();
            }
            bench.record(10 * MINUTE);
        }
    }
    println!("31 days took {:.0?}", start.elapsed());
    assert!(bench.is_in_use());
    check_ages(&bench, 30);
    assert_eq!(bench.files_with(ONCE), [""; 0]);
    bench.compare_with(&bench.store, &[HOUR, DAY, 7 * DAY, 30 * DAY], 0);
    bench.compare(0);
    assert!(bench.store.close(LONG));
    println!("the file: {:.1} MB", megabytes(size(&bench)));
    assert!(size(&bench) <= 25_000_000);
    let db = Connection::open(bench.file()).unwrap();
    for tables in &TABLES {
        let tier = TIERS.iter().find(|tier| tier.step_s == tables.step_s);
        let (kept_s, apps) = tier.map(|tier| (tier.kept_s, tier.apps as i64)).unwrap();
        let rows = i64::from(kept_s / tables.step_s);
        // The oldest are deleted once an hour.
        let most = rows + HOUR / i64::from(tables.step_s) + 2;
        let count = number(&db, &format!("SELECT count(*) FROM {}", tables.pc));
        println!("{}: {count}", tables.pc);
        assert!((rows..=most).contains(&count));
        let count = number(&db, &format!("SELECT count(*) FROM {}", tables.apps));
        println!("{}: {count}", tables.apps);
        assert!((rows * (apps + 1)..=most * (apps + 1)).contains(&count));
    }
    assert_eq!(number(&db, "SELECT count(*) FROM sys_1s"), 60);
    let days = number(&db, "SELECT count(DISTINCT day) FROM app_day");
    assert!((31..=32).contains(&days), "{days}");
}
