use super::*;
use fluent_syntax::parser;
use std::collections::BTreeSet;
use std::sync::Arc;
use tasklumen_core::model::{AppKey, GroupId, Ratio};
use tasklumen_core::rules::ArgName;

#[test]
fn every_file_parses_and_names_each_message_once() {
    let mut names = BTreeSet::new();
    for text in [EN_VERDICTS, EN_INTERFACE] {
        let resource = parser::parse(text).unwrap_or_else(|(_, errors)| panic!("{errors:?}"));
        for entry in resource.body {
            if let fluent_syntax::ast::Entry::Message(message) = entry {
                assert!(
                    names.insert(message.id.name.to_owned()),
                    "{}",
                    message.id.name
                );
            }
        }
    }
}

/// A value of the right kind for every name.
fn arg(name: ArgName) -> Arg {
    match name {
        ArgName::App => Arg::App {
            group: GroupId(5),
            key: AppKey::of_program(None, "app-a.exe"),
            title: Title::Name(Arc::from("App<lit>A")),
        },
        ArgName::Count | ArgName::Minutes | ArgName::Hours => Arg::Count(3),
        ArgName::Drive => Arg::Drive('C'),
        ArgName::Pct | ArgName::Share => Arg::Share(Ratio::try_from(0.25).unwrap()),
        ArgName::Latency => Arg::Latency(120.),
        ArgName::Speed => Arg::Speed(3_500_000.),
        ArgName::Down | ArgName::Up => Arg::Bits(85_000_000.),
        _ => Arg::Bytes(3 << 30),
    }
}

#[test]
fn every_sentence_has_a_text_with_its_values_and_balanced_marks() {
    let texts = Texts::english();
    for &variant in VariantId::ALL {
        let args: Args = variant
            .args()
            .iter()
            .map(|&name| match name {
                ArgName::Minutes => (name, Arg::Minutes(3)),
                ArgName::Hours => (name, Arg::Hours(3)),
                _ => (name, arg(name)),
            })
            .collect();
        let sentence = texts.sentence(variant, &args);
        let plain = sentence.plain();
        assert_ne!(plain, variant.name(), "no text for {variant}");
        // Every mark was read, and every value was there.
        let rest = plain.replace("App<lit>A", "");
        assert!(!rest.contains(['<', '>', '{', '}']), "{variant}: {plain}");
        if variant.args().contains(&ArgName::App) {
            let app: String = sentence
                .paragraphs
                .iter()
                .flatten()
                .filter(|span| span.app)
                .map(|span| span.text.as_str())
                .collect();
            assert!(
                app.contains("App<lit>A"),
                "{variant}: the name is not marked"
            );
        }
    }
}

#[test]
fn a_headline_has_its_subject_at_the_start_of_a_line() {
    let texts = Texts::english();
    let args = Args::from([
        (ArgName::Free, Arg::Bytes(300 << 20)),
        (ArgName::Total, Arg::Bytes(8 << 30)),
        (ArgName::App, arg(ArgName::App)),
        (ArgName::Size, Arg::Bytes(3 << 30)),
    ]);
    let sentence = texts.sentence(VariantId::MemLowNamed, &args);
    assert_eq!(
        sentence.plain(),
        "Your PC is low on memory: 300 MB of 8.0 GB is free. App<lit>A is using the most, 3.0 GB."
    );
    assert_eq!(sentence.paragraphs.len(), 2);
    let second = &sentence.paragraphs[1][0];
    assert!(second.lit && second.app, "{second:?}");
    assert_eq!(sentence.lit(), "App<lit>A");
    let memory = sentence.paragraphs[0].iter().find(|span| span.res).unwrap();
    assert_eq!(memory.text, "memory");
}

#[test]
fn numbers_have_the_units_of_the_language() {
    let units = Units::English;
    assert_eq!(units.bytes(512), "1 KB");
    assert_eq!(units.bytes(300 << 20), "300 MB");
    assert_eq!(units.bytes(999 << 20), "999 MB");
    assert_eq!(units.bytes(1000 << 20), "1.0 GB");
    assert_eq!(units.bytes(8 << 30), "8.0 GB");
    assert_eq!(units.speed(3_500_000.), "3 MB/s");
    assert_eq!(units.bits(85_000_000.), "85 Mbps");
    assert_eq!(units.bits(1_200_000_000.), "1.2 Gbps");
    assert_eq!(units.share(0.254), "25%");
    assert_eq!(units.latency(4.2), "4.2 ms");
    assert_eq!(units.latency(120.), "120 ms");
}

#[test]
fn the_parts_of_windows_have_names_too() {
    let texts = Texts::english();
    assert_eq!(
        texts.title(&Title::SharedHost(4)),
        "Service host (4 services)"
    );
    assert_eq!(texts.title(&Title::VirtualMachines), "Virtual machines");
}

#[test]
fn every_reason_note_and_button_of_the_rules_has_a_text() {
    use tasklumen_core::model::{Page, PageRef, PerfView, RowRef};
    use tasklumen_core::rules::{ActionId, NoteId, ReasonId, SettingsLink};
    let texts = Texts::english();
    let has = |id: &str| texts.bundle.get_message(id).is_some();
    for reason in ReasonId::ALL {
        assert!(has(reason.name()), "{reason}");
    }
    for note in NoteId::ALL {
        assert!(has(note.name()), "{note}");
    }
    let page = |page| {
        ActionId::OpenPage(PageRef {
            page,
            sort: None,
            select: None,
        })
    };
    let actions = [
        ActionId::AskToClose,
        ActionId::AskToReopen,
        page(Page::MemoryMap),
        page(Page::Details),
        page(Page::Performance(PerfView::Memory)),
        page(Page::Startup),
        page(Page::Processes),
        ActionId::OpenPage(PageRef {
            page: Page::Processes,
            sort: None,
            select: Some(RowRef::App(GroupId(1))),
        }),
        ActionId::OpenSettings(SettingsLink::WindowsSecurity),
        ActionId::OpenSettings(SettingsLink::StorageSense),
        ActionId::AboutService,
        ActionId::CoolingHelp,
        ActionId::RecordMinute,
        ActionId::StillSlow,
    ];
    for action in actions {
        assert!(has(action.label()), "{}", action.label());
    }
}

#[test]
fn the_texts_say_their_language() {
    assert_eq!(super::Texts::english().language(), "en-US");
}
