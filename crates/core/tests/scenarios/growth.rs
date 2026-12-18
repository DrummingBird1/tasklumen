//! An app takes more and more memory, or it only looks like it.

use super::{
    pc::{GB, MB, Pc, Periods},
    story::Story,
};
use tasklumen_core::{
    model::{Page, RowRef, Title},
    rules::{ActionId, Evidence, VariantId},
};

const WORKER: &str = "Saltmarsh Backup";

/// The app has `curve` megabytes after so many minutes. Nobody has a window of Tasklumen open.
fn story(title: &str, gb: u64, minutes: u64, curve: impl Fn(f64) -> f64) -> Story {
    let mut pc = Pc::laptop().with_memory(gb).with(Periods::TRAY);
    pc.app(WORKER).commit = megabytes(curve(0.));
    let mut story = Story::new(title, pc);
    for minute in 1..=minutes {
        story.until(minute * 60);
        story.pc.app(WORKER).commit = megabytes(curve(minute as f64));
    }
    story
}

fn megabytes(size: f64) -> u64 {
    (size * MB as f64) as u64
}

/// The first minute in which anything is said about growing memory.
fn first_word(story: &Story) -> Option<u64> {
    let is_growth = |variant: VariantId| variant.name().starts_with("mem-growing");
    let says = story.said.iter().find(|(_, verdict)| {
        let mut also = verdict.also.iter();
        is_growth(verdict.variant()) || also.any(|one| is_growth(one.variant))
    });
    says.map(|(ms, _)| ms / 60_000)
}

#[test]
fn the_more_memory_a_pc_has_the_longer_it_takes() {
    for (gb, after) in [(8, 70), (16, 80), (32, 100), (64, 100)] {
        let smooth = |minute: f64| 900. + 12. * minute;
        let steps = |minute: f64| 900. + 120. * (minute / 10.).floor();
        for (shape, curve) in [
            ("evenly", &smooth as &dyn Fn(f64) -> f64),
            ("in steps", &steps),
        ] {
            let title = format!("120 MB more every ten minutes, {shape}, with {gb} GB");
            let story = story(&title, gb, 125, curve);
            assert_eq!(first_word(&story), Some(after), "{title}");
            let last = story.last();
            if gb == 8 {
                assert_eq!(last.variant(), VariantId::MemGrowingMinutes, "{title}");
                assert_eq!(last.action(), Some(ActionId::AskToReopen), "{title}");
            } else {
                assert_eq!(last.variant(), VariantId::CalmWithNote, "{title}");
                assert_eq!(story.also(), "mem-growing-minutes", "{title}");
            }
        }
    }
}

#[test]
fn a_large_project_takes_its_time_to_load() {
    for loads in [3., 25., 45.] {
        let curve = |minute: f64| 500. + 3072. * (minute / loads).min(1.);
        let title = format!("3 GB in {loads} minutes, and then no more");
        let story = story(&title, 8, 180, curve);
        assert_eq!(
            story.told(),
            "0 verdict-checking, 10 verdict-calm",
            "{title}"
        );
    }
}

#[test]
fn what_is_given_back_is_not_growth() {
    let every_hour = |minute: f64| 600. + 30. * (minute % 60.);
    let story = story(
        "An app that frees its memory every hour",
        8,
        300,
        every_hour,
    );
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn more_tabs_are_more_processes() {
    let pc = Pc::laptop().with(Periods::TRAY);
    let mut story = Story::new("A new tab every five minutes", pc);
    for minute in (5..=150).step_by(5) {
        story.until(minute * 60);
        story.pc.helper("Northwind Browser").commit = 220 * MB;
    }
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn an_app_that_stops_growing_is_not_mentioned_for_long() {
    let curve = |minute: f64| 600. + 3400. * (minute / 120.).min(1.);
    let mut story = story(
        "Evenly to 4 GB in two hours, and then no more",
        8,
        240,
        curve,
    );
    let told = story.told();
    let (_, end) = told.rsplit_once(", ").unwrap();
    let (second, state) = end.split_once(' ').unwrap();
    assert_eq!(state, "verdict-calm", "{told}");
    let minute = second.parse::<u64>().unwrap() / 60;
    assert!((150..=165).contains(&minute), "{told}");

    // The app gives everything back, and the sentence goes within a minute.
    story.pc.app(WORKER).commit = 600 * MB;
    assert_eq!(first_word(&story), Some(70));
}

#[test]
fn what_gives_everything_back_is_no_longer_mentioned() {
    let curve = |minute: f64| {
        if minute < 100. {
            900. + 30. * minute
        } else {
            900.
        }
    };
    let story = story(
        "3 GB more in 100 minutes, and then all of it is free",
        8,
        110,
        curve,
    );
    let told = story.told();
    assert!(told.contains("mem-growing-minutes"), "{told}");
    let (_, end) = told.rsplit_once(", ").unwrap();
    let second: u64 = end.split_once(' ').unwrap().0.parse().unwrap();
    assert!(end.ends_with(" verdict-calm"), "{told}");
    assert!((6000..=6090).contains(&second), "{told}");
}

/// Measured on a real PC, and put into a formula: a service of Windows takes 4 GB in 66 minutes,
/// quickly at first, and opens 15,000 handles meanwhile.
fn leaking_service(minute: f64) -> f64 {
    15. * 1024. + 2048. * minute / (minute + 25.) + 36. * minute
}

#[test]
fn a_service_of_windows_is_called_by_its_name() {
    const SERVICE: &str = "AppX Deployment Service (AppXSVC)";
    let mut pc = Pc::laptop().with_memory(64).with(Periods::TRAY);
    pc.free = 6 * GB;
    let title = "A service of Windows takes more and more memory";
    let mut story = Story::new(title, pc);
    for minute in 0..=150 {
        let now = minute as f64;
        let size = megabytes(leaking_service(now));
        let named = Title::ServiceHost(SERVICE.into());
        let host = story.pc.part("AppXSVC", "svchost.exe", named);
        host.commit = size;
        // Most of it lies on the disk, because nobody reads it any more.
        host.private = 700 * MB;
        host.handles = 62_000 + (235. * now) as u32;
        story.pc.commit = (75 * GB + size, 105 * GB);
        story.until((minute + 1) * 60);
    }
    assert_eq!(first_word(&story), Some(80));

    // First it is a note. When hardly any memory can be promised any more, that comes first.
    let last = story.last();
    assert_eq!(last.variant(), VariantId::MemCommit);
    let note = &last.also[0];
    assert_eq!(note.variant, VariantId::MemGrowingHours);
    let text = super::english::say(note.variant, &note.args);
    assert!(
        text.starts_with("Service Host: AppX Deployment Service"),
        "{text}"
    );
    assert!(!text.contains("svchost"), "{text}");

    // Nobody offers to end a service of Windows.
    let Some(ActionId::OpenPage(link)) = note.action else {
        panic!("{:?}", note.action);
    };
    let process = story
        .pc
        .part("AppXSVC", "svchost.exe", Title::Name("".into()))
        .id;
    assert_eq!(
        (link.page, link.select),
        (Page::Details, Some(RowRef::Process(process)))
    );
    let evidence = &story.last().also[0].evidence;
    let is_it = |line: &Evidence| matches!(line, Evidence::Process { id, .. } if *id == process);
    assert!(evidence.iter().any(is_it), "{evidence:?}");
}
