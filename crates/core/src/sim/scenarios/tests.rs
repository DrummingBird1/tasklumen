//! Checks the scenarios without the rules. The raw counters have to show what the expected sentence
//! says, and in a quiet scenario they must never show anything of the kind.

mod referee;

use super::*;
use crate::{rules::VariantId, sim::Story};
use referee::{Referee, watch};
use std::{
    cmp::Reverse,
    collections::HashSet,
    iter,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

/// The scenarios, and the stories of the demo.
pub(in crate::sim) fn everything() -> Vec<Scenario> {
    let mut all = scenarios();
    all.extend(Story::ALL.iter().map(|story| story.scenario()));
    all
}

#[test]
fn every_sentence_about_a_cause_has_a_scenario() {
    let all = everything();
    let names: HashSet<_> = all.iter().map(Scenario::name).collect();
    assert_eq!(names.len(), all.len(), "two scenarios have the same name");

    let mut missing: Vec<_> = VariantId::ALL
        .iter()
        .filter(|variant| variant.rule().is_some())
        .collect();
    for scenario in &all {
        let said = scenario.headline().into_iter();
        let said: Vec<_> = said.chain(scenario.also().iter().copied()).collect();
        missing.retain(|variant| !said.contains(variant));
    }
    assert!(missing.is_empty(), "no scenario for {missing:?}");
    let quiet = all.iter().filter(|scenario| scenario.is_quiet()).count();
    assert!(quiet >= 15, "{quiet} normal situations");
}

/// Runs the check for every scenario, a few at a time. The long ones come first, so that nobody has
/// to wait for one of them at the end.
fn check(problems: impl Fn(&Scenario) -> Vec<String> + Sync) {
    let mut all = everything();
    all.sort_by_key(|scenario| Reverse(scenario.length_s()));
    let next = AtomicUsize::new(0);
    let work = || -> Vec<String> {
        let mine = iter::from_fn(|| all.get(next.fetch_add(1, Ordering::Relaxed)));
        mine.flat_map(&problems).collect()
    };
    let found: Vec<String> = thread::scope(|scope| {
        let workers = [(); 4].map(|()| scope.spawn(work));
        let found = workers.into_iter().map(|worker| worker.join().unwrap());
        found.flatten().collect()
    });
    assert!(found.is_empty(), "\n{}", found.join("\n"));
}

#[test]
fn the_counters_show_what_the_sentence_says() {
    check(|scenario| {
        let expected = scenario.headline().into_iter();
        let expected = expected.chain(scenario.also().iter().copied());
        let expected: Vec<_> = expected.collect();
        if expected.is_empty() {
            return Vec::new();
        }
        let mut problems = Vec::new();
        for seed in [1, 2] {
            let seen = watch(scenario, seed);
            let end = seen.last_second();
            for variant in &expected {
                if !seen.shows(*variant, end) {
                    let name = scenario.name();
                    let instead = seen.at(end);
                    problems.push(format!("{name}, seed {seed}: no {variant}, but {instead}"));
                }
            }
        }
        problems
    });
}

#[test]
fn a_normal_situation_never_looks_like_trouble() {
    check(|scenario| {
        if !scenario.is_quiet() {
            return Vec::new();
        }
        let mut problems = Vec::new();
        for seed in [1, 2] {
            let seen = watch(scenario, seed);
            let name = scenario.name();
            let wrong = seen.first_sign_of_trouble();
            if let Some((second, variant)) = wrong {
                let values = seen.at(second);
                problems.push(format!("{name}, seed {seed}: {variant}, {values}"));
            } else if !seen.ends_calm() {
                let values = seen.at(seen.last_second());
                problems.push(format!("{name}, seed {seed}: not calm, {values}"));
            }
        }
        problems
    });
}

/// The everyday PCs of the demo, at any time of the day.
#[test]
fn an_ordinary_day_is_calm_all_day() {
    let mut problems = Vec::new();
    let all = scenarios();
    let ordinary = all.iter().filter(|scenario| scenario.is_quiet()).take(8);
    for scenario in ordinary {
        for hour in 0..24 {
            let seen = Referee::at(scenario, hour, hour * 3600).watch(90);
            let name = scenario.name();
            if let Some((second, variant)) = seen.first_sign_of_trouble() {
                let values = seen.at(second);
                problems.push(format!("{name}, hour {hour}: {variant}, {values}"));
            }
            if !seen.ends_calm() {
                let values = seen.at(seen.last_second());
                problems.push(format!("{name}, hour {hour}: not calm, {values}"));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
