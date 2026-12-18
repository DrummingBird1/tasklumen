use super::{block, readings, sentence};
use tasklumen_core::model::{Mono, ProbeSource};
use tasklumen_core::rules::VerdictState;
use tasklumen_core::sim::{SimProbe, Story};
use tasklumen_i18n::Texts;

/// The simulated PC after this many seconds.
fn after(story: Story, seconds: u64) -> SimProbe {
    let source = SimProbe::new(story, 7, 1_766_000_000);
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
    source
}

#[test]
fn while_checking_the_block_counts_the_seconds() {
    let texts = Texts::english();
    let none = block(None, &texts);
    assert_eq!(none.progress, Some((0, 10)));
    assert!(none.button.is_none() && none.reason.is_none());
    let source = after(Story::Calm, 3);
    let snapshot = source.latest();
    let progress = block(snapshot.as_deref(), &texts).progress;
    assert!(
        matches!(progress, Some((count, 10 | 20)) if count >= 1),
        "{progress:?}"
    );
}

#[test]
fn a_finding_has_its_reason_how_sure_a_button_and_a_note() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 60);
    let snapshot = source.latest();
    let verdict = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.verdict.clone())
        .unwrap();
    assert_eq!(
        verdict.state,
        VerdictState::Finding,
        "{}",
        sentence(snapshot.as_deref(), &texts).plain()
    );
    let block = block(snapshot.as_deref(), &texts);
    assert!(block.reason.is_some());
    let sure = block.sure.unwrap();
    assert!(
        sure.ends_with("sure, measured for 45 seconds.") || sure.contains("sure, measured for"),
        "{sure}"
    );
    let button = block.button.unwrap();
    assert!(!button.outlined);
    assert!(
        !button.label.contains('{') && !button.label.starts_with("action-"),
        "{}",
        button.label
    );
    assert!(block.note.is_some_and(|note| !note.starts_with("note-")));
}

#[test]
fn the_calm_page_offers_to_say_that_it_still_feels_slow() {
    let texts = Texts::english();
    let source = after(Story::Calm, 40);
    let snapshot = source.latest();
    let block = block(snapshot.as_deref(), &texts);
    let button = block.button.unwrap();
    assert!(button.outlined);
    assert_eq!(button.label, texts.text("action-feels-slow", &[]).unwrap());
}

#[test]
fn every_reading_has_a_value_or_a_dash() {
    let texts = Texts::english();
    let source = after(Story::Calm, 5);
    let snapshot = source.latest();
    let readings = readings(snapshot.as_deref(), &texts);
    assert_eq!(readings[0].name, "Processor");
    for reading in &readings {
        assert!(!reading.value.is_empty());
        assert!(reading.fill.is_none_or(|fill| (0. ..=1.).contains(&fill)));
    }
    assert!(
        readings[1]
            .detail
            .as_ref()
            .is_some_and(|detail| detail.contains(" / "))
    );
    let empty = super::readings(None, &texts);
    assert!(empty.iter().all(|reading| reading.value == super::MISSING));
}
