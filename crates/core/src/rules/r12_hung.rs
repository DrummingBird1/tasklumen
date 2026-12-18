//! An app does not respond.

use super::{
    Arg, ArgName, Args, Evidence, Picture, Proof, ReasonId, VariantId,
    attribution::App,
    candidate::{Candidate, Span, beyond, count, page},
    condition::{Condition, Sample, Test},
    reading::{Now, Seen},
};
use crate::model::{GroupId, HungWindow, Mono, Page, RowRef, Sig, SignalId};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[SignalId::WinHung, SignalId::WinFocus];

#[derive(Clone, Debug, Default)]
pub(super) struct HungRule {
    seen: Seen,
    apps: Vec<HungApp>,
}

#[derive(Clone, Debug)]
struct HungApp {
    group: GroupId,
    hung: Condition,
    /// The window that has not answered for the longest time.
    since: Mono,
    minimized: bool,
}

impl HungRule {
    /// Windows calls a window hung only after this time.
    const BEFORE_MS: u64 = 5000;

    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        self.read(now);
        let found: Vec<(&HungApp, Span)> = self
            .apps
            .iter()
            .filter_map(|app| {
                let span = Span::of(now.clock, &now.limits.r12.hold, [&app.hung])?;
                Some((app, span.or_reported()))
            })
            .collect();
        let &(first, span) = found.first()?;
        match App::itself(now, first.group) {
            Some(app) if found.len() == 1 => Some(named(now, first, span, &app)),
            _ => many(now, &found),
        }
    }

    fn read(&mut self, now: &Now<'_>) {
        let clock = now.clock;
        let new = self.seen.again(now.frame.windows.at, clock);
        let Some(windows) = now.frame.windows.get() else {
            for app in &mut self.apps {
                app.hung
                    .observe(clock, &now.limits.r12.hold, Sample::Missing);
            }
            return;
        };
        if new.is_none() {
            return;
        }
        let asleep = now.apps.newest().map_or(&[][..], |sweep| &sweep.asleep);
        // Windows stops a packaged app that nobody looks at, and a debugger stops what it is for.
        let counts = |window: &&HungWindow| {
            window.debugged != Sig::Value(true) && !asleep.contains(&window.id)
        };
        let hung = || windows.hung.iter().filter(counts);
        for window in hung() {
            if !self.apps.iter().any(|app| app.group == window.group) {
                self.apps.push(HungApp {
                    group: window.group,
                    hung: Condition::patient(clock.before),
                    since: window.since,
                    minimized: window.minimized,
                });
            }
        }
        for app in &mut self.apps {
            let mine = || hung().filter(|window| window.group == app.group);
            let first = mine().map(|window| window.since).min();
            if let Some(first) = first {
                app.since = first;
                app.minimized = mine().all(|window| window.minimized);
            }
            let test = Test::of(first.is_some(), first.is_none());
            let sample = Sample::level(new, Some(test));
            now.tell(&mut app.hung, &now.limits.r12.hold, sample, None);
        }
        self.apps
            .retain(|app| !app.hung.is_idle() || hung().any(|it| it.group == app.group));
    }
}

impl HungApp {
    fn seconds(&self, now: &Now<'_>) -> usize {
        ((now.clock.since(self.since) + HungRule::BEFORE_MS) / 1000) as usize
    }

    /// How bad it is, and how much more it matters because the user works with it.
    fn weight(&self, now: &Now<'_>) -> (f64, f64) {
        let limits = &now.limits.r12;
        let is_focus = now.focus().is_some_and(|focus| focus.group == self.group);
        let severity = if self.minimized {
            limits.minimized_severity
        } else if is_focus {
            limits.focus_severity
        } else {
            limits.severity
        };
        (severity, now.relevance(Some(self.group)))
    }
}

fn named(now: &Now<'_>, one: &HungApp, span: Span, app: &App) -> Candidate {
    let (severity, relevance) = one.weight(now);
    let args = Args::from([(ArgName::App, app.arg())]);
    let confidence = now.limits.r12.confidence;
    let select = Some(RowRef::App(one.group));
    let mut found = Candidate::new(VariantId::HungNamed, args, severity, confidence, span)
        .opens(page(Page::Processes, None, select));
    found.subject = Some(app.subject);
    found.weight.relevance = relevance;
    let seconds = one.seconds(now);
    let limit = count((HungRule::BEFORE_MS / 1000) as usize);
    let line = beyond(SignalId::WinHung, count(seconds), limit, &one.hung);
    found.evidence.push(line);
    let whole = |time: usize| time.try_into().unwrap_or(u32::MAX);
    let (reason, time) = match seconds {
        0..120 => (ReasonId::HungSeconds, (ArgName::Count, count(seconds))),
        120..7200 => {
            let minutes = Arg::Minutes(whole(seconds / 60));
            (ReasonId::HungMinutes, (ArgName::Minutes, minutes))
        }
        _ => {
            let hours = Arg::Hours(whole(seconds / 3600));
            (ReasonId::HungHours, (ArgName::Hours, hours))
        }
    };
    let args = Args::from([time]);
    found.proof = Some(Proof {
        reason,
        args,
        second: None,
        picture: Picture::None,
    });
    found
}

/// Also for a single app if nobody knows yet what it is called.
fn many(now: &Now<'_>, found: &[(&HungApp, Span)]) -> Option<Candidate> {
    let weights = found.iter().map(|(app, _)| app.weight(now));
    let (severity, relevance) = weights.reduce(|one, other| {
        let worse = (other.0 * other.1).total_cmp(&(one.0 * one.1)).is_gt();
        if worse { other } else { one }
    })?;
    let spans = found.iter().map(|(_, span)| *span);
    let span = spans.min_by_key(|span| span.since)?;
    let args = Args::from([(ArgName::Count, count(found.len()))]);
    let confidence = now.limits.r12.confidence;
    let mut candidate = Candidate::new(VariantId::HungMany, args, severity, confidence, span)
        .opens(page(Page::Processes, None, None));
    candidate.weight.relevance = relevance;
    let table = now.frame.apps.get();
    candidate
        .evidence
        .extend(found.iter().filter_map(|(app, _)| {
            Some(Evidence::App {
                group: app.group,
                title: table?.group(app.group)?.title.clone(),
                value: count(app.seconds(now)),
            })
        }));
    candidate.proof = Some(Proof {
        reason: ReasonId::HungMany,
        args: Args::default(),
        second: None,
        picture: Picture::None,
    });
    Some(candidate)
}
