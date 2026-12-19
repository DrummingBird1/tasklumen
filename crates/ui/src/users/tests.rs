use super::*;
use tasklumen_core::model::{Consumer, Demand, Mono, Page, ProbeSource, Surface};
use tasklumen_core::sim::{SimProbe, Story};

/// The PC after these seconds, with the page Users on the screen: only it reads the sessions.
fn after(story: Story, seconds: u64) -> SimProbe {
    let source = SimProbe::new(story, 7, 1_766_000_000);
    source.set_demand(
        Consumer::Window,
        Demand {
            surface: Surface::Visible,
            page: Page::Users,
            ..Demand::none()
        },
    );
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
    source
}

#[test]
fn the_clock_is_the_local_time_of_the_sign_in() {
    // 2025-12-17 08:57:00 UTC, in 100 ns since 1601.
    let start = (1_765_961_820 + 11_644_473_600) * 10_000_000;
    assert_eq!(clock(start, 0), "08:57");
    assert_eq!(clock(start, 2 * 3600), "10:57");
    assert_eq!(clock(start, -9 * 3600), "23:57");
    assert_eq!(tenths(0.), "0");
    assert_eq!(tenths(19.94), "19.9");
}

#[test]
fn the_people_and_windows_add_up_to_the_pc_and_the_other_person_comes_first() {
    let texts = Texts::english();
    let source = after(Story::Calm, 30);
    let snapshot = source.latest();
    let table = table(snapshot.as_deref(), &View::default(), 0, &texts).unwrap();
    let tops: Vec<&Line> = table
        .lines
        .iter()
        .filter(|line| matches!(line.kind, Kind::Person | Kind::Windows))
        .collect();
    let procs = snapshot
        .as_ref()
        .unwrap()
        .procs
        .data
        .value()
        .unwrap()
        .rows
        .len();
    let counted: usize = tops.iter().map(|line| line.count.unwrap()).sum();
    assert_eq!(counted, procs);
    assert_eq!(tops.last().unwrap().kind, Kind::Windows);
    assert_eq!(tops[0].word.as_deref(), Some("You"));
    let sessions = snapshot
        .as_ref()
        .unwrap()
        .sessions
        .data
        .value()
        .unwrap()
        .len();
    if sessions > 1 {
        // The other person is selected and open, with their apps under them.
        let chosen = table.lines.iter().find(|line| line.selected).unwrap();
        assert_ne!(chosen.word.as_deref(), Some("You"));
        assert_eq!(chosen.open, Some(true));
        assert!(table.title.contains("is signed in"), "{}", table.title);
    } else {
        assert_eq!(table.title, "Only you are signed in to this PC.");
    }
    for column in 0..4 {
        assert!(table.lines.iter().filter(|line| line.top[column]).count() <= 1);
    }
}

#[test]
fn an_opened_person_shows_the_largest_apps_first_and_the_rest_in_one_row() {
    let texts = Texts::english();
    let source = after(Story::MemoryPressure, 30);
    let snapshot = source.latest();
    let own = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.sessions.data.value())
        .and_then(|sessions| sessions.iter().find(|session| session.own))
        .map(|session| session.id)
        .unwrap();
    let view = View {
        selected: Some(Who::Person(own)),
        open: vec![Who::Person(own)],
        chosen: true,
    };
    let table = table(snapshot.as_deref(), &view, 0, &texts).unwrap();
    let apps: Vec<&Line> = table
        .lines
        .iter()
        .filter(|line| line.kind == Kind::App)
        .collect();
    assert!(!apps.is_empty() && apps.len() <= APPS);
    assert!(
        apps.windows(2)
            .all(|pair| pair[0].gigabytes >= pair[1].gigabytes)
    );
    let under: Vec<&Line> = table
        .lines
        .iter()
        .filter(|line| matches!(line.kind, Kind::App | Kind::More))
        .collect();
    assert!(under.last().unwrap().last);
    assert_eq!(under.iter().filter(|line| line.last).count(), 1);
    if let Some(more) = table.lines.iter().find(|line| line.kind == Kind::More) {
        assert!(more.name.ends_with("more processes"), "{}", more.name);
    }
    // Alone, the title says so; with somebody else, it says what you use.
    let people = snapshot.unwrap().sessions.data.value().unwrap().len();
    if people == 1 {
        assert_eq!(table.title, "Only you are signed in to this PC.");
    } else {
        assert!(table.title.contains("is using"), "{}", table.title);
    }
}

#[test]
fn narrow_windows_lose_signed_in_and_processor_first() {
    assert_eq!(fit(1000.), [true; 4]);
    assert_eq!(
        fit(244. + MEMORY + 2. * NUMBER + 10.),
        [false, false, true, true]
    );
    assert_eq!(fit(244. + MEMORY + NUMBER), [false, false, false, true]);
    assert_eq!(fit(400.), [false; 4]);
}
