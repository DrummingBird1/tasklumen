//! Gives every finding a score, lets a cause take in its symptoms, and picks the headline.

use super::{
    Evidence, Level, RuleId, Slot, VariantId, candidate::Candidate, math::seconds, reading::Now,
    thresholds::Rank, track::Clock,
};
use crate::model::Mono;
use std::cmp::Reverse;

/// On a tie the first one counts.
const ORDER: [RuleId; 12] = [
    RuleId::R12,
    RuleId::R01,
    RuleId::R03,
    RuleId::R02,
    RuleId::R04,
    RuleId::R06,
    RuleId::R05,
    RuleId::R08,
    RuleId::R09,
    RuleId::R11,
    RuleId::R10,
    RuleId::R07,
];

/// The places for findings on the screen.
#[derive(Clone, Debug, Default)]
pub(super) struct Ranking {
    headline: Option<Place>,
    /// The last headline, until another finding takes its place.
    last: Option<Place>,
    /// Who has been clearly above the headline, and for how many milliseconds.
    rivals: Vec<(RuleId, u64)>,
    also: Vec<Place>,
}

/// A finding as it is shown. Its numbers change less often than the readings.
#[derive(Clone, Debug)]
pub(super) struct Place {
    pub(super) shown: Candidate,
    /// What it says was true a moment ago.
    pub(super) ended: bool,
    since: Mono,
    refreshed: Mono,
}

impl Ranking {
    /// There are never more of these lines.
    const ALSO: usize = 2;

    pub(super) fn order(&mut self, now: &Now<'_>, mut found: Vec<Candidate>) {
        let limits = &now.limits.rank;
        absorb(limits, &mut found);
        give_way(limits, &mut found);
        let place = |one: &Candidate| {
            let order = ORDER.iter().position(|rule| *rule == one.rule);
            (Reverse(one.score()), order)
        };
        found.sort_by_key(place);

        let headline = self.lead(limits, now.clock, &found);
        let leader = headline.map(|one| one.rule);
        let before = self.headline.take();
        self.headline = headline.map(|one| follow(now, before.as_slice(), one));
        match (&self.headline, before) {
            (Some(_), _) => self.last = None,
            (None, Some(before)) => {
                let ended = true;
                self.last = Some(Place { ended, ..before });
            }
            (None, None) => {}
        }
        let members = self.members(now, &found, leader);
        let also = members.into_iter().map(|one| follow(now, &self.also, one));
        self.also = also.collect();
    }

    pub(super) fn headline(&self) -> Option<&Place> {
        self.headline.as_ref()
    }

    /// The headline, or the last one if nothing holds it up any more.
    pub(super) fn last(&self) -> Option<&Place> {
        self.headline.as_ref().or(self.last.as_ref())
    }

    pub(super) fn also(&self) -> &[Place] {
        &self.also
    }

    /// Keeps the headline until another one has been clearly higher for a while.
    fn lead<'a>(
        &mut self,
        limits: &Rank,
        clock: Clock,
        found: &'a [Candidate],
    ) -> Option<&'a Candidate> {
        let mut able = found.iter().filter(|one| can_lead(limits, one));
        let kept = self.headline.as_ref().and_then(|place| {
            let rule = place.shown.rule;
            Some((place.since, able.clone().find(|one| one.rule == rule)?))
        });
        let Some((since, kept)) = kept else {
            self.rivals.clear();
            return able.next();
        };
        let above = able.clone().filter(|one| {
            one.rule != kept.rule && one.score() >= kept.score() + tenths(limits.margin)
        });
        let rivals = above.map(|one| {
            let before = self.rivals.iter().find(|(rule, _)| *rule == one.rule);
            (one.rule, before.map_or(0, |(_, time)| *time) + clock.step())
        });
        self.rivals = rivals.collect();

        // Nothing matters more than the app in front that does not answer.
        let hangs = |one: &&Candidate| {
            kept.rule == RuleId::R02
                && one.rule == RuleId::R12
                && one.weight.relevance > 1.
                && one.score() >= kept.score()
        };
        if let Some(hung) = able.clone().find(hangs) {
            return Some(hung);
        }
        if clock.since(since) < seconds(limits.shown_s) {
            return Some(kept);
        }
        let wins = |one: &&Candidate| {
            let mut rivals = self.rivals.iter();
            rivals.any(|(rule, time)| *rule == one.rule && *time >= seconds(limits.rival_s))
        };
        able.find(wins).or(Some(kept))
    }

    /// The lines below the headline. Their order stays until one of them comes or goes.
    fn members<'a>(
        &self,
        now: &Now<'_>,
        found: &'a [Candidate],
        leader: Option<RuleId>,
    ) -> Vec<&'a Candidate> {
        let limits = &now.limits.rank;
        let able = || {
            found.iter().filter(|one| {
                Some(one.rule) != leader
                    && !one.span.early
                    && !one.span.is_over(&now.limits.states)
                    && one.score() >= tenths(limits.also)
            })
        };
        let before = self.also.iter();
        let mut members: Vec<&Candidate> = before
            .filter_map(|place| able().find(|one| one.rule == place.shown.rule))
            .collect();
        let mut changed = members.len() != self.also.len();
        for one in able() {
            if members.iter().any(|member| member.rule == one.rule) {
                continue;
            }
            if members.len() < Self::ALSO {
                members.push(one);
                changed = true;
                continue;
            }
            let weakest = members
                .iter_mut()
                .min_by_key(|member| (member.first, member.score()));
            if let Some(weakest) = weakest {
                let higher = one.score() >= weakest.score() + tenths(limits.margin);
                if !weakest.first && (one.first || higher) {
                    *weakest = one;
                    changed = true;
                }
            }
        }
        if changed {
            members.sort_by_key(|one| found.iter().position(|it| it.rule == one.rule));
        }
        members.sort_by_key(|one| !one.first);
        members
    }
}

/// What stands in this place now. The numbers change only every few seconds, and not at all while
/// it gets better.
fn follow(now: &Now<'_>, before: &[Place], one: &Candidate) -> Place {
    let clock = now.clock;
    let ended = one.span.is_over(&now.limits.states);
    let Some(old) = before.iter().find(|place| place.shown.rule == one.rule) else {
        return Place {
            shown: one.clone(),
            ended,
            since: clock.now,
            refreshed: clock.now,
        };
    };
    let shown = &old.shown;
    let reason = |one: &Candidate| one.proof.as_ref().map(|proof| proof.reason);
    let same = shown.variant == one.variant
        && shown.subject == one.subject
        && shown.action == one.action
        && shown.span.early == one.span.early
        && reason(shown) == reason(one);
    let waits = clock.since(old.refreshed) < seconds(now.limits.rank.numbers_s);
    let eases = one.span.eases();
    let keeps = same && (waits || eases);
    let mut shown = if keeps { shown.clone() } else { one.clone() };
    shown.weight = one.weight;
    if !eases {
        // The seconds go on.
        shown.span = one.span;
    }
    Place {
        shown,
        ended,
        since: old.since,
        refreshed: if keeps { old.refreshed } else { clock.now },
    }
}

fn tenths(score: f64) -> u32 {
    (score * 10. + 0.5).floor() as u32
}

fn can_lead(limits: &Rank, one: &Candidate) -> bool {
    one.slot == Slot::Headline && one.score() >= tenths(limits.headline)
}

/// A cause takes in its symptoms. Then the sentence says "Windows is installing updates" and not
/// "the processor is busy", and is as urgent as the worse one of the two.
fn absorb(limits: &Rank, found: &mut Vec<Candidate>) {
    const TABLE: [(RuleId, &[RuleId]); 5] = [
        (RuleId::R05, &[RuleId::R02, RuleId::R03, RuleId::R09]),
        (RuleId::R06, &[RuleId::R02, RuleId::R03]),
        (RuleId::R01, &[RuleId::R03]),
        (RuleId::R01, &[RuleId::R07]),
        (RuleId::R09, &[RuleId::R02, RuleId::R03]),
    ];
    for (parent, children) in TABLE {
        for child in children {
            let at = |rule| found.iter().position(|one: &Candidate| one.rule == rule);
            let (Some(parent), Some(child)) = (at(parent), at(*child)) else {
                continue;
            };
            let raised = |parent: &Candidate, child: &Candidate| {
                let mut raised = parent.clone();
                raised.weight.severity = raised.weight.severity.max(child.weight.severity);
                raised
            };
            let pair = found.get(parent).zip(found.get(child));
            let raised = pair
                .filter(|(parent, child)| explains(limits, parent, child))
                .map(|(parent, child)| raised(parent, child))
                // Otherwise the only sentence that fits could vanish.
                .filter(|raised| can_lead(limits, raised));
            let Some(mut raised) = raised else {
                continue;
            };
            if let Some(child) = found.get(child) {
                raised.evidence.extend(lines_of(child, &raised));
            }
            if let Some(place) = found.get_mut(parent) {
                *place = raised;
            }
            found.remove(child);
        }
    }
}

/// The measurements of a symptom that its cause does not show already.
fn lines_of(child: &Candidate, parent: &Candidate) -> Vec<Evidence> {
    let signal = |line: &Evidence| match line {
        Evidence::Limit { signal, .. } => Some(*signal),
        _ => None,
    };
    let lines = child.evidence.iter().filter(|line| {
        let mine = signal(line);
        mine.is_some() && !parent.evidence.iter().any(|line| signal(line) == mine)
    });
    lines.cloned().collect()
}

/// The cause makes so much of the load that the symptom would not be there without it.
fn explains(limits: &Rank, parent: &Candidate, child: &Candidate) -> bool {
    let has_no_number = matches!(
        parent.variant,
        VariantId::UpdateRunning | VariantId::AvScanPlain | VariantId::UpdateRestart
    );
    let has_another_cause = matches!(
        child.variant,
        VariantId::CpuDriver
            | VariantId::CpuOneCore
            | VariantId::DiskBusyOther
            | VariantId::DiskSlow
            | VariantId::DiskSilent
    );
    // The busy process hosts Windows Update together with other services. Its name would only be
    // "Windows services", and the log says what Windows is doing.
    let is_host = |one: &Candidate| {
        let group = one.subject.map(|subject| subject.group());
        group.is_some() && parent.facts.hidden_in.contains(&group)
    };
    if matches!(child.rule, RuleId::R02 | RuleId::R03) && !has_another_cause && is_host(child) {
        return !parent.span.early || child.span.early;
    }
    // What may be wrong does not take the place of what is certain.
    if has_no_number || has_another_cause || (parent.span.early && !child.span.early) {
        return false;
    }
    let (cause, symptom) = (&parent.facts, &child.facts);
    let most = |part: Option<f64>| part.is_some_and(|part| part >= limits.takes_load);
    match (parent.rule, child.rule) {
        (RuleId::R05 | RuleId::R06, RuleId::R02) => most(cause.load_part),
        (RuleId::R05, RuleId::R03) => symptom.windows_disk && most(cause.io_part),
        (RuleId::R06, RuleId::R03) => most(cause.io_part),
        (RuleId::R05, RuleId::R09) => most(if symptom.by_disk {
            cause.io_part
        } else {
            cause.load_part
        }),
        (RuleId::R01, RuleId::R03) => {
            let reads = cause.page_reads.zip(symptom.reads);
            let most = reads.is_some_and(|(for_memory, all)| {
                all > 0. && for_memory >= limits.takes_reads * all
            });
            symptom.page_file_disk && most
        }
        (RuleId::R01, RuleId::R07) => {
            let group = |one: &Candidate| one.subject.map(|subject| subject.group());
            parent.variant == VariantId::MemLowGrowing && group(parent) == group(child)
        }
        // With one app that does most of the work, its name says more.
        (RuleId::R09, RuleId::R02) => cause.top_load.is_some_and(|top| top < limits.takes_load),
        (RuleId::R09, RuleId::R03) => cause.top_io.is_some_and(|top| top < limits.takes_load),
        _ => false,
    }
}

/// Two findings make room for one that says more.
fn give_way(limits: &Rank, found: &mut [Candidate]) {
    let leads = |one: &&Candidate| can_lead(limits, one);
    let is_named = |one: &Candidate| {
        let level = one.subject.map(|subject| subject.level());
        matches!(one.rule, RuleId::R02 | RuleId::R03) && level == Some(Level::Named)
    };
    let names_app = found.iter().filter(leads).any(is_named);
    // An app that waits for memory or for the disk often looks as if it hangs.
    let makes_wait = |one: &Candidate| matches!(one.rule, RuleId::R01 | RuleId::R03);
    let has_to_wait = found.iter().filter(leads).any(makes_wait);
    for one in found {
        let is_focus = one.weight.relevance > 1.;
        if (one.rule == RuleId::R09 && names_app)
            || (one.rule == RuleId::R12 && has_to_wait && !is_focus)
        {
            one.slot = Slot::Also;
            one.first = one.rule == RuleId::R12;
        }
    }
}
