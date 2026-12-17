//! Which headline was on the screen, and for how long.

use super::{
    apps::{Apps, name_of},
    stretches::Stretch,
};
use crate::{
    history::{StoredVerdict, TimeRange, UserMark},
    model::{AppKey, Mono},
    rules::{Arg, Args, Finding, VariantId, Verdict, VerdictState},
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

#[derive(Clone, Debug, Default)]
pub(super) struct Episodes {
    current: Option<Episode>,
    /// The last one that was worth keeping. Its sentence can still be on the screen.
    ended: Option<(u64, StoredVerdict)>,
    /// When the user said for the last time that the PC feels slow.
    marked: Option<Mono>,
    next_number: u64,
    changed: BTreeMap<u64, StoredVerdict>,
}

#[derive(Clone, Debug)]
struct Episode {
    number: u64,
    since: Mono,
    /// It was there for long enough, or the user reacted to it.
    kept: bool,
    verdict: StoredVerdict,
}

/// What shorter headlines say is not worth keeping.
const SHORTEST: Duration = Duration::from_secs(10);
/// For so long a second press on the same button says nothing new.
const SAME_MARK: Duration = Duration::from_secs(60);

impl Episodes {
    pub(super) fn push(&mut self, now: Mono, second: i64, verdict: &Verdict, apps: &Apps) {
        let is_sure = verdict.state == VerdictState::Finding && !verdict.early && !verdict.ended;
        let headline = verdict.headline.as_ref().filter(|_| is_sure);
        let headline = headline.map(|finding| (finding, app_of(&finding.args)));
        // Of an app that the user does not want to have here, nothing is kept.
        let headline =
            headline.filter(|(_, app)| !app.as_ref().is_some_and(|(key, _)| apps.is_left_out(key)));

        let goes_on = match (&self.current, &headline) {
            (Some(current), Some((finding, app))) => current.is_about(finding, app.as_ref()),
            _ => false,
        };
        if !goes_on {
            self.end(second);
        }
        let Some((finding, app)) = headline else {
            return;
        };
        match &mut self.current {
            Some(current) => {
                if current.update(finding, app) && current.kept {
                    self.changed.insert(current.number, current.verdict.clone());
                }
            }
            None => {
                let number = self.next_number;
                self.next_number += 1;
                self.current = Some(Episode {
                    number,
                    since: now,
                    kept: false,
                    verdict: StoredVerdict {
                        t_start: second,
                        t_end: None,
                        rule: Some(finding.rule),
                        variant: finding.variant,
                        app,
                        args: finding.args.clone().without_app(),
                        score: finding.score,
                        user: None,
                    },
                });
            }
        }
        if let Some(current) = &self.current
            && now.since(current.since) >= SHORTEST
        {
            self.keep();
        }
    }

    /// Nothing is known about the time until the next frame.
    pub(super) fn end(&mut self, second: i64) {
        if let Some(mut current) = self.current.take()
            && current.kept
        {
            current.verdict.t_end = Some(second.max(current.verdict.t_start));
            let number = current.number;
            self.changed.insert(number, current.verdict.clone());
            self.ended = Some((number, current.verdict));
        }
    }

    fn keep(&mut self) {
        if let Some(current) = &mut self.current
            && !current.kept
        {
            current.kept = true;
            self.changed.insert(current.number, current.verdict.clone());
        }
    }

    pub(super) fn mark(&mut self, now: Mono, second: i64, what: UserMark) {
        match what {
            UserMark::ActionUsed => {
                self.keep();
                let current = self.current.as_mut();
                let current = current.map(|current| (current.number, &mut current.verdict));
                let ended = self.ended.as_mut();
                let ended = ended.map(|(number, verdict)| (*number, verdict));
                if let Some((number, verdict)) = current.or(ended) {
                    verdict.user = Some(what);
                    self.changed.insert(number, verdict.clone());
                }
            }
            UserMark::StillSlow => {
                let before = self.marked.replace(now);
                if before.is_some_and(|before| now.since(before) < SAME_MARK) {
                    return;
                }
                let number = self.next_number;
                self.next_number += 1;
                let verdict = StoredVerdict {
                    t_start: second,
                    t_end: Some(second),
                    rule: None,
                    variant: VariantId::UnsureNormal,
                    app: None,
                    args: Args::default(),
                    score: 0.,
                    user: Some(what),
                };
                self.changed.insert(number, verdict);
            }
        }
    }

    /// Drops everything that a chosen verdict says, also what was not taken yet.
    pub(super) fn forget(&mut self, is_chosen: impl Fn(&StoredVerdict) -> bool) {
        self.changed.retain(|_, verdict| !is_chosen(verdict));
        self.current.take_if(|current| is_chosen(&current.verdict));
        self.ended.take_if(|(_, verdict)| is_chosen(verdict));
    }

    /// Those that are new or different since the last call, with their numbers.
    pub(super) fn take(&mut self) -> BTreeMap<u64, StoredVerdict> {
        std::mem::take(&mut self.changed)
    }
}

impl Episode {
    /// The same rule about the same app. A rule can find something before it knows the app.
    fn is_about(&self, finding: &Finding, app: Option<&(AppKey, Arc<str>)>) -> bool {
        let same_app = match (&self.verdict.app, app) {
            (Some((one, _)), Some((other, _))) => one == other,
            _ => true,
        };
        self.verdict.rule == Some(finding.rule) && same_app
    }

    /// Keeps the sentence that says the most: one with a name, and then the one with the highest
    /// score. `true` if it changed.
    fn update(&mut self, finding: &Finding, app: Option<(AppKey, Arc<str>)>) -> bool {
        let before = &self.verdict;
        let is_better = match (&before.app, &app) {
            (None, Some(_)) => true,
            (Some(_), None) => false,
            _ => finding.score > before.score,
        };
        if is_better {
            self.verdict.variant = finding.variant;
            self.verdict.args = finding.args.clone().without_app();
            self.verdict.score = finding.score;
            self.verdict.app = app;
        }
        is_better
    }
}

/// Whether any part of it lies in this time. A headline without an end was there until the end of
/// the recording.
pub(in crate::history) fn touches(
    verdict: &StoredVerdict,
    range: TimeRange,
    stretches: &[Stretch],
) -> bool {
    let start = verdict.t_start;
    let recorded = || {
        let around = |stretch: &&Stretch| (stretch.start..stretch.end).contains(&start);
        let ends = stretches.iter().filter(around).map(|stretch| stretch.end);
        ends.max()
    };
    let end = verdict.t_end.or_else(recorded).unwrap_or(start);
    start < range.end && (end > range.start || start >= range.start)
}

fn app_of(args: &Args) -> Option<(AppKey, Arc<str>)> {
    args.iter().find_map(|(_, arg)| match arg {
        Arg::App { key, title, .. } => Some((key.clone(), name_of(title, key))),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{super::stretches::Began, *};
    use crate::{
        model::{GroupId, Ratio, Title},
        rules::{ArgName, Confidence, RuleId, Slot},
    };

    fn finding(rule: RuleId, variant: VariantId, app: Option<&str>, score: f32) -> Verdict {
        let share = Arg::Share(Ratio::ZERO);
        let args = match app {
            Some(app) => Args::from([
                (
                    ArgName::App,
                    Arg::App {
                        group: GroupId(1),
                        key: AppKey::of_program(None, app),
                        title: Title::Name(app.into()),
                    },
                ),
                (ArgName::Share, share),
            ]),
            None => Args::from([(ArgName::Share, share)]),
        };
        Verdict {
            state: VerdictState::Finding,
            headline: Some(Finding {
                rule,
                variant,
                args,
                subject: None,
                evidence: Default::default(),
                score,
                confidence: Confidence::High,
                slot: Slot::Headline,
                action: None,
                since: Mono(0),
            }),
            ..Verdict::checking()
        }
    }

    /// Shows each verdict for so many seconds.
    fn show(episodes: &mut Episodes, scenes: &[(Verdict, u64)]) -> Vec<StoredVerdict> {
        let mut second = 0;
        for (verdict, seconds) in scenes {
            for _ in 0..*seconds {
                let apps = Apps::default();
                episodes.push(Mono(second * 1000), second as i64, verdict, &apps);
                second += 1;
            }
        }
        episodes.take().into_values().collect()
    }

    #[test]
    fn only_a_headline_that_stays_is_kept() {
        let cpu = || finding(RuleId::R02, VariantId::CpuNamed, Some("a.exe"), 40.);
        let early = Verdict {
            early: true,
            ..cpu()
        };
        let ended = Verdict {
            ended: true,
            ..cpu()
        };
        let calm = || Verdict {
            state: VerdictState::Calm,
            ..Verdict::checking()
        };
        let mut episodes = Episodes::default();
        let short = [(early.clone(), 60), (cpu(), 10), (calm(), 5)];
        assert_eq!(show(&mut episodes, &short), []);
        let mut episodes = Episodes::default();
        let long = [(early, 3), (cpu(), 11), (ended, 5), (calm(), 5)];
        let kept = show(&mut episodes, &long);
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].t_start, kept[0].t_end), (3, Some(14)));
        assert_eq!(kept[0].app.as_ref().unwrap().1.as_ref(), "a.exe");
        // The name of the app is not among the numbers.
        assert_eq!(kept[0].args.iter().count(), 1);
    }

    #[test]
    fn a_name_that_comes_later_belongs_to_the_same_headline() {
        let busy = |app, score| finding(RuleId::R03, VariantId::DiskBusy, app, score);
        let mut episodes = Episodes::default();
        let scenes = [
            (busy(None, 70.), 20),
            (busy(Some("a.exe"), 50.), 20),
            (busy(None, 90.), 20),
            (busy(Some("b.exe"), 60.), 20),
        ];
        let kept = show(&mut episodes, &scenes);
        let names: Vec<_> = kept
            .iter()
            .map(|one| (one.t_start, one.t_end, &*one.app.as_ref().unwrap().1))
            .collect();
        assert_eq!(names, [(0, Some(60), "a.exe"), (60, None, "b.exe")]);
        assert_eq!(kept[0].score, 50.);
    }

    #[test]
    fn the_marks_of_the_user_are_kept_at_once() {
        let mut episodes = Episodes::default();
        let heat = || finding(RuleId::R04, VariantId::ThrottleHeat, None, 30.);
        show(&mut episodes, &[(heat(), 3)]);
        episodes.mark(Mono(3000), 3, UserMark::ActionUsed);
        let kept: Vec<_> = episodes.take().into_values().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].user, Some(UserMark::ActionUsed));

        episodes.mark(Mono(4000), 4, UserMark::StillSlow);
        episodes.mark(Mono(5000), 5, UserMark::StillSlow);
        let kept: Vec<_> = episodes.take().into_values().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].rule, kept[0].t_end), (None, Some(4)));
        assert_eq!(kept[0].variant, VariantId::UnsureNormal);
        assert_eq!(kept[0].user, Some(UserMark::StillSlow));
    }

    #[test]
    fn a_headline_belongs_to_every_hour_that_it_touches() {
        let mut episodes = Episodes::default();
        let heat = finding(RuleId::R04, VariantId::ThrottleHeat, None, 30.);
        let kept = show(&mut episodes, &[(heat, 20)]);
        let open = &kept[0];
        let recorded = [Stretch {
            start: -100,
            end: 20,
            began: Began::Start,
            windows_started: None,
            quit: false,
            missing: Vec::new(),
        }];
        let touches = |verdict, start, end| touches(verdict, TimeRange { start, end }, &recorded);
        assert!(touches(open, 0, 1) && touches(open, 15, 30));
        assert!(!touches(open, 20, 30) && !touches(open, -5, 0));
        let closed = StoredVerdict {
            t_end: Some(10),
            ..open.clone()
        };
        assert!(touches(&closed, 5, 8) && touches(&closed, -5, 1));
        assert!(!touches(&closed, 10, 20) && !touches(&closed, -5, 0));
        let nobody_saw = StoredVerdict {
            t_start: 500,
            ..open.clone()
        };
        assert!(touches(&nobody_saw, 500, 501) && !touches(&nobody_saw, 501, 600));
    }
}
