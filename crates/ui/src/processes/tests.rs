use super::{Kind, Measure, View, find, offer, table, target};
use tasklumen_core::model::{Actions, Mono, ProbeSource, RowRef, Section};
use tasklumen_core::sim::{SimProbe, Story};
use tasklumen_i18n::Texts;

fn after(story: Story, seconds: u64) -> SimProbe {
    let source = SimProbe::new(story, 7, 1_766_000_000);
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
    source
}

#[test]
fn the_largest_app_comes_first_and_is_lit() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let view = View {
        sort: Some(Measure::Processor),
        ..View::default()
    };
    let table = table(snapshot.as_deref(), &view, &texts).unwrap();
    assert_eq!(table.rows[0].kind, Kind::Section);
    let first = &table.rows[1];
    assert_eq!(first.name, "Lanternfish Video");
    assert!(first.lit);
    assert!(first.cells[0].top);
    assert_eq!(first.cells[0].bar, Some(1.));
    assert!(table.heads[0].sorted);
    assert!(table.title.ends_with("of memory."), "{}", table.title);
}

#[test]
fn an_opened_app_shows_its_processes_and_a_selection_changes_the_title() {
    let texts = Texts::english();
    let source = after(Story::MemoryPressure, 10);
    let snapshot = source.latest();
    let apps = snapshot.as_ref().unwrap().apps.data.value().unwrap();
    let group = apps.iter().find(|group| group.members.len() > 1).unwrap();
    let mut view = View::default();
    view.open.insert(group.id);
    view.selected = Some(RowRef::App(group.id));
    let table = table(snapshot.as_deref(), &view, &texts).unwrap();
    let at = table
        .rows
        .iter()
        .position(|row| row.id == Some(RowRef::App(group.id)))
        .unwrap();
    assert_eq!(table.rows[at].open, Some(true));
    assert!(table.rows[at].selected);
    let members = table.rows[at + 1..]
        .iter()
        .take_while(|row| row.kind == Kind::Process)
        .count();
    assert_eq!(members, group.members.len());
    assert!(
        table.title.contains(&texts.title(&group.title)),
        "{}",
        table.title
    );
}

#[test]
fn every_number_is_written_and_nothing_above_zero_is_zero() {
    assert_eq!(Measure::Memory.text(1024. * 1024.), "0.01 GB");
    assert_eq!(Measure::Processor.text(0.0001), "0.1%");
    assert_eq!(Measure::Processor.text(0.), "0");
    assert_eq!(Measure::Memory.text(4.1 * 1024. * 1024. * 1024.), "4.10 GB");
    let texts = Texts::english();
    let source = after(Story::Calm, 5);
    let snapshot = source.latest();
    let table = table(snapshot.as_deref(), &View::default(), &texts).unwrap();
    for row in table.rows.iter().filter(|row| row.kind != Kind::Section) {
        assert_eq!(row.cells.len(), table.heads.len());
        assert!(row.cells.iter().all(|cell| !cell.text.is_empty()));
    }
}

#[test]
fn an_ended_app_leaves_the_table_and_windows_is_never_offered() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let apps = snapshot.as_ref().unwrap().apps.data.value().unwrap();
    let hog = apps
        .iter()
        .find(|group| texts.title(&group.title) == "Lanternfish Video")
        .unwrap();
    let found = target(snapshot.as_deref(), RowRef::App(hog.id), &texts).unwrap();
    assert_eq!(found.ids.last(), Some(&hog.lead));
    assert_eq!(found.ids.len(), hog.members.len());
    assert!(!found.windows);
    let part = apps
        .iter()
        .find(|group| group.section == Section::Windows)
        .unwrap();
    let windows = target(snapshot.as_deref(), RowRef::App(part.id), &texts).unwrap();
    assert!(windows.windows && !windows.closable);

    for id in &found.ids {
        let _ = source.end(*id);
    }
    let begins = source.begins().0;
    source.pump(Mono(begins + 42_000));
    let snapshot = source.latest();
    let table = table(snapshot.as_deref(), &View::default(), &texts).unwrap();
    assert!(table.rows.iter().all(|row| row.name != "Lanternfish Video"));
}

#[test]
fn letters_are_found_whatever_their_case() {
    assert_eq!(find("Lanternfish Video", "fish v"), Some(7..13));
    assert_eq!(find("Lanternfish Video", "LANTERN"), Some(0..7));
    assert_eq!(find("Größe", "ÖSS"), None);
    assert_eq!(find("Größe", "öß"), Some(2..6));
    assert_eq!(find("Lanternfish", ""), None);
    assert_eq!(find("Lanternfish", "fishes"), None);
}

#[test]
fn the_filter_keeps_the_apps_that_match_and_counts_their_processes() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let all = table(snapshot.as_deref(), &View::default(), &texts).unwrap();
    let total = snapshot
        .as_ref()
        .unwrap()
        .procs
        .data
        .value()
        .unwrap()
        .rows
        .len();
    let hog = all
        .rows
        .iter()
        .find(|row| row.name == "Lanternfish Video")
        .and_then(|row| row.id)
        .unwrap();
    let mut view = View {
        filter: " lantern".to_owned(),
        ..View::default()
    };
    // Opened apps are closed while filtering.
    if let RowRef::App(id) = hog {
        view.open.insert(id);
    }
    let found = table(snapshot.as_deref(), &view, &texts).unwrap();
    let apps: Vec<_> = found
        .rows
        .iter()
        .filter(|row| row.kind == Kind::App)
        .collect();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].name, "Lanternfish Video");
    assert_eq!(apps[0].found, Some(0..7));
    assert!(found.rows.iter().all(|row| row.kind != Kind::Process));
    assert_eq!(found.count, format!("2 of {total}"));
    assert_eq!(found.title, "2 processes match \u{201c}lantern\u{201d}.");
    assert_eq!(found.show_all, Some(format!("Show all {total} processes")));
    assert_eq!(all.show_all, None);

    // A PID finds its app, although the name does not hold the digits.
    let snapshot = snapshot.as_deref().unwrap();
    let RowRef::App(id) = hog else { unreachable!() };
    let lead = snapshot.apps.data.value().unwrap().group(id).unwrap().lead;
    view.filter = lead.pid.to_string();
    let by_pid = table(Some(snapshot), &view, &texts).unwrap();
    let row = by_pid.rows.iter().find(|row| row.id == Some(hog)).unwrap();
    assert_eq!(row.found, None);

    view.filter = "zzqx".to_owned();
    let nothing = table(Some(snapshot), &view, &texts).unwrap();
    assert!(nothing.rows.is_empty());
    assert_eq!(nothing.title, "Nothing matches \u{201c}zzqx\u{201d}.");
}

#[test]
fn the_menu_offers_what_can_be_done_and_the_tree_of_what_an_app_started() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let snapshot = snapshot.as_deref();
    let apps = snapshot.unwrap().apps.data.value().unwrap();
    let procs = snapshot.unwrap().procs.data.value().unwrap();

    let hog = apps
        .iter()
        .find(|group| texts.title(&group.title) == "Lanternfish Video")
        .unwrap();
    let menu = offer(snapshot, RowRef::App(hog.id), &texts).unwrap();
    assert!(menu.target.closable);
    assert_eq!(menu.copy, format!("Lanternfish Video\t{}", hog.lead.pid));
    assert!(menu.eco_on);
    assert_eq!(menu.eco.len(), hog.members.len());

    // A part of Windows has no efficiency mode from here.
    let windows = apps
        .iter()
        .find(|group| group.section == Section::Windows)
        .unwrap();
    let menu = offer(snapshot, RowRef::App(windows.id), &texts).unwrap();
    assert!(menu.eco.is_empty());

    // Every tree ends with the app itself, and each process in it was started by one before.
    let mut trees = 0;
    for group in apps.iter() {
        let menu = offer(snapshot, RowRef::App(group.id), &texts).unwrap();
        let Some(tree) = menu.tree else {
            continue;
        };
        trees += 1;
        let (started, own) = tree.ids.split_at(tree.ids.len() - menu.target.ids.len());
        assert_eq!(own, menu.target.ids.as_slice());
        assert!(!started.is_empty());
        for (at, id) in started.iter().enumerate() {
            let parent = procs.get(*id).and_then(|row| row.parent).unwrap();
            assert!(
                own.contains(&parent) || started[at + 1..].contains(&parent),
                "{} started by one that ends later",
                texts.title(&group.title)
            );
        }
    }
    assert!(trees > 0, "no app of the story started another one");
}
