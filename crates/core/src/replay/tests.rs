use super::*;
use crate::{
    model::{
        AppGroup, AppKey, GroupId, ProcId, ProcRow, Ratio, Sec, Sig, Title, Why, unix_seconds,
    },
    rules::{Arg, ArgName, Engine, Evidence, Frame, Thresholds, VariantId},
    sim::{SimProbe, Story, scenarios},
};
use std::time::Duration;

mod example;

/// 12 March 2026, 14:00 UTC.
const START: i64 = 1_773_324_000;

/// The text of a whole recording, as the window saves it.
fn record(statics: &Statics, snapshots: &[Arc<Snapshot>]) -> String {
    let mut recorder = Recorder::default();
    let mut lines = vec![Recorder::header(statics, &snapshots[0]).to_line().unwrap()];
    for snapshot in snapshots {
        lines.push(recorder.anonymous(snapshot).to_line().unwrap());
    }
    lines.join("\n")
}

/// A recording with an empty snapshot at each of these times.
fn empty(times_ms: &[u64]) -> Recording {
    let first = Snapshot::empty(1, Mono(0), 0, Why::NotSampledYet);
    let snapshots = (1..).zip(times_ms);
    Recording {
        header: Recorder::header(&SimProbe::new(Story::Calm, 1, START).statics(), &first),
        snapshots: snapshots
            .map(|(seq, at)| Snapshot::empty(seq, Mono(*at), 0, Why::NotSampledYet))
            .collect(),
    }
}

/// Whatever is in two places of a snapshot is the same in both.
fn check_that_it_fits_together(snapshot: &Snapshot) {
    let (Some(procs), Some(apps)) = (snapshot.procs.get(), snapshot.apps.get()) else {
        return;
    };
    for app in apps.iter() {
        assert!(app.members.contains(&app.lead), "{:?}", app.title);
        for id in &app.members {
            assert_eq!(procs.get(*id).map(|row| row.group), Some(app.id));
        }
    }
    for row in &procs.rows {
        let app = apps.group(row.group).unwrap();
        assert!(app.members.contains(&row.id), "{}", row.name);
    }
    for service in snapshot.services.get().into_iter().flatten() {
        assert!(service.proc.is_none_or(|id| procs.get(id).is_some()));
    }
    for window in snapshot.windows.get().into_iter().flat_map(|it| &it.tops) {
        assert!(procs.get(window.id).is_some());
    }
    let verdict = snapshot.verdict.as_deref().into_iter();
    for finding in verdict.flat_map(|it| it.headline.iter().chain(&it.also)) {
        if let Some(Arg::App { group, key, title }) = finding.args.get(ArgName::App) {
            let same = |app: &AppGroup| (&app.key, &app.title) == (key, title);
            assert!(apps.group(*group).is_none_or(same), "{key}");
        }
        for evidence in &finding.evidence {
            match evidence {
                Evidence::App { group, title, .. } => {
                    assert!(apps.group(*group).is_none_or(|app| app.title == *title));
                }
                Evidence::Process { id, name } => {
                    assert!(procs.get(*id).is_none_or(|row| row.name == *name), "{name}");
                }
                Evidence::Limit { .. } => {}
            }
        }
    }
}

#[test]
fn a_replay_shows_the_same_at_the_same_times() {
    let source = SimProbe::new(Story::Calm, 5, START);
    let mut passed = Duration::ZERO;
    let mut shown: Vec<(Duration, Arc<Snapshot>)> = Vec::new();
    // Nobody pumps in exactly equal steps.
    for step in 0..60 {
        source.pump(source.begins().plus(passed));
        let latest = source.latest().unwrap();
        if shown
            .last()
            .is_none_or(|(_, before)| before.seq != latest.seq)
        {
            shown.push((passed, latest));
        }
        passed += Duration::from_millis(130 + 97 * (step % 5));
    }
    assert!(shown.len() > 10);

    let snapshots: Vec<_> = shown.iter().map(|(_, it)| it.clone()).collect();
    let text = record(&source.statics(), &snapshots);
    let recording = Recording::parse(text.as_bytes()).unwrap();
    let mut recorder = Recorder::default();
    let expected: Vec<_> = snapshots.iter().map(|it| recorder.anonymous(it)).collect();
    assert_eq!(recording.snapshots, expected);

    let replay = ReplayProbe::new(recording);
    let news = replay.subscribe(Consumer::Window);
    // The clock of the PC that plays it has nothing to do with that of the other one.
    let begins = Mono(77);
    for ((passed, _), expected) in shown.iter().zip(&expected) {
        replay.pump(begins.plus(*passed));
        assert_eq!(replay.latest().as_deref(), Some(expected));
        assert!(news.try_recv().is_ok());
    }
}

#[test]
fn who_comes_late_gets_the_newest_snapshot_and_after_the_last_one_it_stands_still() {
    let replay = ReplayProbe::new(empty(&[60_000, 61_000, 62_000, 70_000]));
    let news = replay.subscribe(Consumer::Window);
    assert_eq!(replay.latest(), None);
    let steps = [
        (0, 1, true),
        (999, 1, false),
        (2500, 3, true),
        // The clock must not go back, but if it does, nothing is shown twice.
        (1000, 3, false),
        (9999, 3, false),
        (10_000, 4, true),
        (3_600_000, 4, false),
    ];
    for (passed, seq, is_new) in steps {
        replay.pump(Mono(5000 + passed));
        assert_eq!(replay.latest().unwrap().seq, seq, "after {passed} ms");
        assert_eq!(news.try_recv().is_ok(), is_new, "after {passed} ms");
    }
}

#[test]
fn nobody_waits_for_a_pc_that_is_not_there() {
    let replay = ReplayProbe::new(empty(&[]));
    let news = replay.subscribe(Consumer::Cli);
    let id = replay.request(Consumer::Cli, Query::StartupItems);
    assert!(news.try_recv().is_ok());
    let answer = replay.take(id).unwrap();
    assert_eq!((answer.done, answer.result), (true, Err(Refused::NotFound)));
    replay.pump(Mono(1));
    assert_eq!(replay.latest(), None);
}

#[test]
fn a_recording_that_was_cut_off_loses_only_its_last_line() {
    let source = SimProbe::new(Story::Calm, 5, START);
    source.pump(source.begins());
    let first = source.latest().unwrap();
    let text = record(&source.statics(), &[first.clone(), first]);
    let cut = &text[..text.len() - 20];
    assert_eq!(Recording::parse(cut.as_bytes()).unwrap().snapshots.len(), 1);
}

/// If this fails because something is new in a snapshot, the new field needs a default. Only if
/// there can be none, [`Recording::FORMAT`] goes up.
#[test]
fn a_recording_from_the_first_version_can_still_be_read() {
    let recording = Recording::parse(include_bytes!("tests/format-1.jsonl")).unwrap();
    assert_eq!(recording.header.format, 1);
    let snapshot = &recording.snapshots[0];
    assert_eq!(snapshot.procs.get().unwrap().rows.len(), 7);
    let verdict = snapshot.verdict.as_ref().unwrap();
    assert_eq!(verdict.variant(), VariantId::MemLowNamed);
    assert!(verdict.args().fit(verdict.variant()));
    check_that_it_fits_together(snapshot);
}

/// Prints the file for the test above. It is made once for each format, and then it stays as it is.
#[test]
#[ignore = "prints tests/format-1.jsonl"]
fn make_a_recording_for_a_new_format() {
    let statics = SimProbe::new(Story::Calm, 1, START).statics();
    println!("{}", record(&statics, &[example::snapshot().into()]));
}

#[test]
fn nothing_private_is_left_in_a_recording() {
    let snapshot = Arc::new(example::snapshot());
    let before = snapshot.to_line().unwrap().to_lowercase();
    let statics = SimProbe::new(Story::Calm, 1, START).statics();
    let after = record(&statics, &[snapshot.clone(), snapshot]).to_lowercase();
    for private in example::PRIVATE {
        assert!(before.contains(private), "{private} is not in the example");
        assert!(!after.contains(private), "{private}");
    }
}

#[test]
fn the_parts_of_a_recording_still_fit_together() {
    let snapshot = example::snapshot();
    check_that_it_fits_together(&snapshot);
    let snapshot = Recorder::default().anonymous(&snapshot);
    check_that_it_fits_together(&snapshot);

    // The rules look for these.
    let procs = snapshot.procs.get().unwrap();
    let services = snapshot.services.get().unwrap();
    let service = |name: &str| services.iter().find(|service| &*service.name == name);
    let launcher = service("DcomLaunch").unwrap().proc.unwrap();
    let worker = procs.rows.iter().find(|row| &*row.name == "TiWorker.exe");
    assert_eq!(worker.unwrap().parent, Some(launcher));
    assert!(service("TrustedInstaller").is_some());
    // What somebody else installed is in there only while it runs.
    assert_eq!(services.len(), 3);
    let system = &procs.rows[0];
    assert!(system.id.is_part_of_windows() && &*system.name == "System");
}

#[test]
fn an_app_keeps_its_name_in_the_whole_recording() {
    let mut recorder = Recorder::default();
    let mut name = |group: u32, key: AppKey, main: ProcId| {
        let mut snapshot = Snapshot::empty(1, example::AT, START, Why::NotSampledYet);
        let app = example::app(group, key, example::photo_title(), &[main]);
        snapshot.apps = Sec::new(snapshot.at, vec![app].into());
        snapshot.procs = example::procs(vec![example::row(main, None, "Melville.exe", group)]);
        let snapshot = recorder.anonymous(&snapshot);
        let app = &snapshot.apps.get().unwrap()[0];
        let row = &snapshot.procs.get().unwrap().rows[0];
        (app.title.clone(), row.name.to_string(), app.key.clone())
    };
    // First nobody knows more than the name of the file.
    let by_file = AppKey::of_program(None, "Melville.exe");
    let first = name(5, by_file, example::PHOTO);
    let notes = AppKey::of_package("Melville.Notes_8wekyb3d8bbwe");
    let other = name(7, notes, example::NOTES);
    let known = name(5, example::photo_key(), example::PHOTO);
    let restarted = name(90, example::photo_key(), example::started(7000, 9000));
    assert_eq!(first.0, Title::Name("App-A".into()));
    assert_eq!(first.1, "App-A.exe");
    assert_eq!(other.0, Title::Name("App-B".into()));
    assert_eq!(first, known);
    assert_eq!(known, restarted);
}

#[test]
fn it_is_still_known_how_long_ago_something_was_but_not_when() {
    let mut recorder = Recorder::default();
    let before = example::snapshot();
    let mut later = example::snapshot();
    // In between, somebody sets the clock back by an hour.
    later.at = before.at.plus(Duration::from_secs(10));
    later.unix_s = before.unix_s + 10 - 3600;
    let anonymous = recorder.anonymous(&before);
    assert_eq!((anonymous.at, anonymous.unix_s), (before.at, 90_000));
    assert_eq!(anonymous.last_start, before.last_start);
    assert_eq!(anonymous.events[0].at, before.events[0].at);
    assert_eq!(anonymous.events[0].unix_s, 89_400);
    let photo = &anonymous.procs.get().unwrap().rows[4];
    assert_eq!(unix_seconds(photo.id.start), 4000);
    assert_eq!(unix_seconds(anonymous.signin.into_value().unwrap()), 60);
    assert_eq!(recorder.anonymous(&later).unix_s, 90_010 - 3600);
}

#[test]
fn a_recording_has_a_limited_size() {
    let mut snapshot = example::snapshot();
    let id = |number: u32| example::started(number * 4, u64::from(number));
    let mut rows: Vec<ProcRow> = (1000..5000)
        .map(|number| example::row(id(number), None, "melville.exe", 1000 + number / 10))
        .collect();
    rows[3003].cpu = Sig::Value(Ratio::FULL);
    rows[3055].ws_private = 4 << 30;
    let groups = (1100..1500).map(|group| {
        let members: Vec<_> = (0..10)
            .map(|place| id((group - 1000) * 10 + place))
            .collect();
        let key = AppKey::of_program(None, &format!("melville-{group}.exe"));
        example::app(group, key, Title::Name("Melville".into()), &members)
    });
    snapshot.apps = Sec::new(snapshot.at, groups.collect::<Vec<_>>().into());
    snapshot.procs = example::procs(rows);
    // Small processes that something else in the snapshot points at.
    let mut windows = snapshot.windows.get().unwrap().clone();
    windows.tops.clear();
    windows.focus = None;
    windows.hung[0].id = id(4777);
    windows.hung[0].group = GroupId(1477);
    snapshot.windows = Sec::new(snapshot.at, windows);
    let mut services = snapshot.services.get().unwrap().clone();
    for service in &mut services {
        service.proc = Some(id(4321));
    }
    snapshot.services = Sec::new(snapshot.at, services);

    let mut recorder = Recorder::default();
    let small = recorder.anonymous(&snapshot);
    check_that_it_fits_together(&small);
    let procs = small.procs.get().unwrap();
    assert!(procs.rows.len() <= Recorder::MOST_PROCESSES);
    assert!(
        procs
            .rows
            .iter()
            .any(|row| row.cpu == Sig::Value(Ratio::FULL))
    );
    assert!(procs.rows.iter().any(|row| row.ws_private == 4 << 30));
    let hung = &small.windows.get().unwrap().hung[0];
    assert_eq!(procs.get(hung.id).unwrap().group, hung.group);
    assert_eq!(small.services.get().unwrap().len(), 4);
    assert!(small.to_line().unwrap().len() < 1 << 20);

    while !recorder.is_full() {
        recorder.anonymous(&snapshot);
    }
    assert_eq!(recorder.anonymous(&snapshot).seq, 1);
}

/// An anonymous recording is there to find out why the rules said something. So everything that
/// they need has to be in it.
#[test]
fn the_rules_say_the_same_about_an_anonymous_recording() {
    let names = [
        "a browser with far too many tabs",
        "many small apps work at the same time",
        "a backup of everything on a hard disk",
        "Windows installs an update",
        "an update in a process with many other services",
        "a full scan",
        "many apps start after the sign-in on a hard disk",
        "a game is downloaded",
        "three apps no longer answer",
    ];
    for scenario in scenarios() {
        if !names.contains(&scenario.name()) {
            continue;
        }
        let length = scenario.length_s().min(180);
        let name = scenario.name().to_owned();
        let source = SimProbe::play(scenario, 3, START);
        let mut recorder = Recorder::default();
        let mut engine = Engine::new(Thresholds::default());
        for second in 0..length {
            source.pump(source.begins().plus(Duration::from_secs(second)));
            let snapshot = recorder.anonymous(&source.latest().unwrap());
            check_that_it_fits_together(&snapshot);
            let verdict = engine.tick(&Frame::from(&snapshot));
            let before = snapshot.verdict.as_deref();
            assert_eq!(Some(&verdict), before, "{name}, after {second} s");
        }
    }
}
