//! The whole way from the raw counters to the sentence, and to the history. These tests need
//! everything that stands in between.

use super::{
    meter::{START, curious},
    source::after,
};
use crate::{
    history::{HistoryRead, MemStore, Metric, Past, Resource, TIERS, TimeRange},
    model::{AppKind, Consumer, Demand, Page, ProbeSource, ProcId, SignalId, Snapshot, Surface},
    naming::{Role, RowName},
    rules::{Thresholds, VariantId as V, VerdictState},
    sim::{Scenario, SimProbe, Story, scenarios::tests::everything},
};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// The story up to this second.
fn play(probe: &SimProbe, seconds: u64) -> Arc<Snapshot> {
    for ms in [0, 150] {
        probe.pump(after(probe, ms));
    }
    for second in 1..=seconds {
        probe.pump(after(probe, second * 1000));
    }
    probe.latest().expect("the first pump makes one")
}

/// What the rules say is different from what the scenario expects.
fn problem(scenario: &Scenario) -> Option<String> {
    let probe = SimProbe::play(scenario.clone(), 1, START);
    play(&probe, 0);
    let mut last = None;
    for second in 1..=scenario.length_s() {
        probe.pump(after(&probe, second * 1000));
        let verdict = probe.latest()?.verdict.clone()?;
        let found = verdict.headline.iter().chain(&verdict.also);
        let found: Vec<_> = found.map(|finding| finding.variant).collect();
        if scenario.is_quiet() && !found.is_empty() {
            return Some(format!("{second} s: {found:?}"));
        }
        last = Some(verdict);
    }
    let last = last?;
    let headline = last.headline.as_ref().map(|finding| finding.variant);
    let also: Vec<_> = last.also.iter().map(|finding| finding.variant).collect();
    let complete = scenario.also().iter().all(|one| also.contains(one));
    let calm = !scenario.is_quiet() || last.state == VerdictState::Calm;
    let fits = headline == scenario.headline() && complete && calm;
    (!fits).then(|| format!("{:?} {headline:?} {also:?}", last.state))
}

#[test]
fn the_rules_find_what_each_scenario_is_about() {
    let problems: Vec<String> = everything()
        .iter()
        .filter_map(|scenario| Some(format!("{}: {}", scenario.name(), problem(scenario)?)))
        .collect();
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_signal_becomes_a_value() {
    let probe = SimProbe::new(Story::Calm, 1, START);
    for (consumer, demand) in curious() {
        probe.set_demand(consumer, demand);
    }
    let snapshot = play(&probe, 70);
    let missing: Vec<_> = SignalId::ALL
        .iter()
        // The fan stands still while the card has nothing to do. A driver that knows no fan says
        // the same.
        .filter(|id| **id != SignalId::GpuFan)
        .filter(|id| snapshot.signal(**id).value().is_none())
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn the_screen_has_rows_with_every_kind_of_name() {
    let probe = SimProbe::new(Story::Calm, 1, START);
    let snapshot = play(&probe, 1);
    let list = snapshot.procs.get().expect("it was read");
    let rows: Vec<ProcId> = list.rows.iter().map(|row| row.id).collect();
    probe.set_demand(
        Consumer::Window,
        Demand {
            surface: Surface::Visible,
            page: Page::Processes,
            rows: rows.iter().copied().collect(),
            ..Demand::none()
        },
    );
    probe.pump(after(&probe, 2000));
    let snapshot = probe.latest().expect("there was one before");
    let names: Vec<RowName> = rows
        .iter()
        .filter_map(|id| RowName::of(&snapshot, *id))
        .collect();
    let has = |wanted: &dyn Fn(&RowName) -> bool| names.iter().any(wanted);
    for role in Role::ALL {
        assert!(has(&|name| *name == RowName::Role(*role)), "{role:?}");
    }
    assert!(has(&|name| matches!(name, RowName::Window { more: 0, .. })));
    assert!(has(&|name| matches!(
        name,
        RowName::Window { more: 1.., .. }
    )));
    assert!(has(
        &|name| matches!(name, RowName::Services(all) if all.len() == 1)
    ));
    assert!(has(
        &|name| matches!(name, RowName::Services(all) if all.len() > 1)
    ));
    assert!(has(&|name| matches!(name, RowName::Program(_))));
}

/// Otherwise the history would show the same app twice.
#[test]
fn the_past_knows_the_apps_that_run_now() {
    let probe = SimProbe::new(Story::Calm, 1, START);
    let snapshot = play(&probe, 3);
    let groups = snapshot.apps.get().expect("they were read").iter();
    let running: HashMap<_, AppKind> = groups.map(|group| (&group.key, group.kind)).collect();
    let newest = probe.past().filter_map(|piece| match piece {
        Past::Bucket { step_s, apps, .. } if step_s == TIERS[0].step_s => Some(apps),
        _ => None,
    });
    let newest = newest.last().expect("the last hour has some");
    for app in newest.iter().filter(|app| app.kind != AppKind::Others) {
        assert_eq!(running.get(&app.key), Some(&app.kind), "{app:?}");
    }
}

/// The calm page and the timeline have something to show from the first moment.
#[test]
fn a_store_takes_the_past_and_goes_on_with_the_story() {
    let probe = SimProbe::new(Story::CpuHog, 1, START);
    let store = MemStore::with_past(probe.past());
    let last = |hours: u64| TimeRange::last(Duration::from_secs(hours * 3600), START);
    for hours in [1, 24, 30 * 24] {
        let load = store.series(Metric::Cpu, last(hours), 300);
        let gaps = load.points.iter().filter(|(_, load)| load.is_none());
        let gaps = gaps.count();
        assert!(gaps > 0 && load.points.len() - gaps > 50, "{hours} hours");
        let top = store.top_apps(last(hours), Resource::Cpu, 5);
        assert_eq!(top.len(), 5, "{hours} hours");
    }
    let month = last(30 * 24);
    assert_eq!(store.verdicts(last(1)).len(), 1);
    assert!(store.verdicts(month).len() >= 9);
    assert!(store.runs(month).len() > 10);
    assert!(!store.app_totals(last(48)).is_empty());
    assert!(store.recorded_until().is_some_and(|until| until <= START));

    probe.record(store.clone());
    play(&probe, 60);
    assert!(store.recorded_until().is_some_and(|until| until > START));
}

/// How close each whole minute of this scenario came to what a rule would report.
///
/// And whether the sentence is still the same after so long.
fn strains(scenario: &Scenario, seconds: u64) -> (Vec<Option<f32>>, bool) {
    let probe = SimProbe::play(scenario.clone(), 1, START);
    let store = MemStore::default();
    probe.record(store.clone());
    let now = play(&probe, seconds);
    let limits = Thresholds::default();
    let range = TimeRange::last(Duration::from_mins(60), START + 3600);
    let minutes = store.minutes(range);
    let strain = minutes
        .iter()
        .map(|minute| limits.strain(minute, &now, false));
    let verdict = now.verdict.as_ref();
    let headline = verdict.and_then(|it| it.headline.as_ref());
    let stays = headline.map(|it| it.variant) == scenario.headline();
    (strain.collect(), stays)
}

/// The picture of the last hour and the main sentence agree.
#[test]
fn the_last_hour_shows_a_minute_as_the_rules_see_it() {
    let mut problems = Vec::new();
    let mut seen = 0;
    for scenario in everything() {
        // Nothing but the load of the PC itself is in that picture.
        let is_load = scenario.headline().is_some_and(|variant| {
            matches!(
                variant,
                V::CpuNamed
                    | V::CpuForeground
                    | V::CpuMany
                    | V::CpuBusy
                    | V::DiskBusyNamed
                    | V::DiskBusyLikely
                    | V::DiskBusy
                    | V::DiskSlow
                    | V::DiskSilent
                    | V::ThrottleHeat
                    | V::ThrottlePower
            )
        });
        if scenario.length_s() > 600 || !(is_load || scenario.is_quiet()) {
            continue;
        }
        let (strains, stays) = strains(&scenario, scenario.length_s() + 180);
        if strains.len() < 3 || !stays {
            // The PC slept, somebody moved the clock, or the story goes on with something else.
            continue;
        }
        seen += 1;
        let is_high = |strain: &Option<f32>| strain.is_some_and(|it| it >= 1.);
        let fits = if is_load {
            strains[1..].iter().all(is_high)
        } else {
            !strains.iter().any(is_high)
        };
        if !fits {
            problems.push(format!("{}: {strains:?}", scenario.name()));
        }
    }
    assert!(seen >= 30, "{seen} scenarios");
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
