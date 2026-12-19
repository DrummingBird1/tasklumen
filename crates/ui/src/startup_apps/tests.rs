use super::*;
use tasklumen_core::model::{Consumer, Mono, ProbeSource, Query, Why};
use tasklumen_core::sim::{SimProbe, Story};

fn item(name: &str, enabled: Sig<bool>, impact: Sig<Impact>, source: StartupSource) -> StartupItem {
    StartupItem {
        name: name.into(),
        publisher: Sig::Unavailable(Why::NotSupported),
        command: format!("C:\\{name}.exe").into(),
        source,
        enabled,
        disabled_at: None,
        running: None,
        needs_admin: false,
        impact,
    }
}

fn answered(items: Vec<StartupItem>) -> Asked {
    let mut asked = Asked {
        id: Some(RequestId(1)),
        ..Asked::default()
    };
    asked.take(Answer {
        done: true,
        result: Ok(Found::Startup(items)),
    });
    asked
}

#[test]
fn the_apps_that_start_come_first_and_the_heaviest_lead_each_group() {
    let texts = Texts::english();
    let asked = answered(vec![
        item(
            "Linden Mail",
            Sig::Value(false),
            Sig::Value(Impact::High),
            StartupSource::UserRun,
        ),
        item(
            "Merrow Updater",
            Sig::Value(true),
            Sig::Value(Impact::Low),
            StartupSource::ScheduledTask,
        ),
        item(
            "Harbor Sync",
            Sig::Value(true),
            Sig::Value(Impact::High),
            StartupSource::UserRun,
        ),
        item(
            "Kestrel Audio",
            Sig::Value(true),
            Sig::Unavailable(Why::NotSampledYet),
            StartupSource::MachineRun,
        ),
    ]);
    assert_eq!(asked.id, None);
    let Page::Table {
        title,
        count,
        groups,
    } = page(&asked, &texts)
    else {
        panic!("a table");
    };
    assert_eq!(title, "3 apps start with Windows.");
    assert_eq!(count, "4 entries");
    assert_eq!(groups.len(), 2);
    let names: Vec<&str> = groups[0].rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Harbor Sync", "Merrow Updater", "Kestrel Audio"]);
    assert_eq!(groups[0].rows[1].kind.as_deref(), Some("Scheduled task"));
    assert_eq!(groups[1].rows[0].on, Some(false));
    let unmeasured = &groups[0].rows[2].impact;
    assert_eq!(unmeasured.text, crate::now::MISSING);
    assert!(unmeasured.why.is_some());
    assert!(groups[0].rows[0].publisher.why.is_some());
}

#[test]
fn before_the_answer_it_reads_and_an_empty_list_says_so() {
    let texts = Texts::english();
    assert!(matches!(page(&Asked::default(), &texts), Page::Reading(_)));
    assert_eq!(
        page(&answered(Vec::new()), &texts),
        Page::Nothing("No app starts with Windows.".into())
    );
    let mut refused = Asked::default();
    refused.take(Answer {
        done: true,
        result: Err(Refused::AccessDenied),
    });
    assert!(matches!(page(&refused, &texts), Page::Failed(_)));
}

#[test]
fn the_simulated_pc_answers_and_the_selection_is_kept_by_its_key() {
    let texts = Texts::english();
    let source = SimProbe::new(Story::Calm, 7, 1_766_000_000);
    let id = source.request(Consumer::Window, Query::StartupItems);
    source.pump(Mono(source.begins().0));
    let mut asked = Asked {
        id: Some(id),
        ..Asked::default()
    };
    asked.take(source.take(id).expect("an answer"));
    let keys = keys(&asked, &texts);
    assert!(!keys.is_empty());
    asked.selected = Some(keys[0].clone());
    let Page::Table { groups, .. } = page(&asked, &texts) else {
        panic!("a table");
    };
    let chosen: Vec<&Row> = groups
        .iter()
        .flat_map(|group| &group.rows)
        .filter(|row| row.selected)
        .collect();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].key, keys[0]);
}
