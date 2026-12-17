//! What one rule says in one frame, before anybody compares it with the other rules.

use super::{
    ActionId, Arg, Args, Basis, Confidence, Evidence, Finding, Hold, Proof, ReasonId, RuleId, Slot,
    Subject, VariantId,
    attribution::{App, Leader},
    condition::Condition,
    math::{ratio, seconds},
    reading::{Now, highest},
    sweep::Amounts,
    thresholds::{Rank, States},
    track::{Clock, Minute},
};
use crate::model::{Column, GroupId, Mono, Page, PageRef, PerfView, RowRef, SignalId};
use smallvec::SmallVec;

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub(super) rule: RuleId,
    pub(super) variant: VariantId,
    pub(super) args: Args,
    pub(super) subject: Option<Subject>,
    pub(super) evidence: SmallVec<[Evidence; 6]>,
    pub(super) weight: Weight,
    /// The confidence in what is said. In the weight it can be another one, see [`Steady`].
    confidence: f64,
    pub(super) slot: Slot,
    /// It takes the first one of the lines below the headline.
    pub(super) first: bool,
    pub(super) action: Option<ActionId>,
    pub(super) span: Span,
    /// Only for a sentence that can be the headline.
    pub(super) proof: Option<Proof>,
    pub(super) facts: Facts,
}

/// What decides which finding comes first.
#[derive(Clone, Copy, Debug)]
pub(super) struct Weight {
    /// How bad it is, from 0 to 100.
    pub(super) severity: f64,
    confidence: f64,
    /// More than 1 if it is about what the user works with, less if it is about something else.
    pub(super) relevance: f64,
}

/// Since when it has been true, and how that was measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub(super) since: Mono,
    /// It has not been true for long enough to be sure.
    pub(super) early: bool,
    pub(super) basis: Basis,
    /// It began to count in this frame.
    begins: bool,
    /// For this many milliseconds the means of the last seconds have met no limit at which it
    /// begins. `None`: they do.
    weak: Option<u64>,
    /// For this many milliseconds they have met all limits at which it ends.
    easing: Option<u64>,
}

/// What tells a cause from its symptoms. Shares are from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Facts {
    /// How much of the load of the processor the cause makes, and how much of what is read and
    /// written.
    pub(super) load_part: Option<f64>,
    pub(super) io_part: Option<f64>,
    /// The same for the app with the most.
    pub(super) top_load: Option<f64>,
    pub(super) top_io: Option<f64>,
    /// It began because of the disk and not because of the processor.
    pub(super) by_disk: bool,
    pub(super) windows_disk: bool,
    pub(super) page_file_disk: bool,
    /// Reads per second of this disk, and those that bring memory back.
    pub(super) reads: Option<f64>,
    pub(super) page_reads: Option<f64>,
    /// Groups that do this work and something else in the same process. So its amount is not known.
    pub(super) hidden_in: [Option<GroupId>; 3],
}

impl Span {
    /// Of all conditions that hold a finding up, the one that began first counts.
    ///
    /// `None`: none of them holds.
    pub(super) fn of<'a>(
        clock: Clock,
        hold: &Hold,
        conditions: impl IntoIterator<Item = &'a Condition>,
    ) -> Option<Self> {
        let mut holding: SmallVec<[&Condition; 3]> = conditions
            .into_iter()
            .filter(|condition| condition.counts())
            .collect();
        let early = !holding.iter().any(|condition| condition.is_active());
        holding.retain(|condition| early || condition.is_active());
        let first = holding.iter().min_by_key(|condition| condition.begun())?;
        // `None` is the smallest one, so one that still holds is enough.
        let weak = holding.iter().map(|condition| condition.weak(clock)).min();
        let easing = holding
            .iter()
            .map(|condition| condition.easing(clock))
            .min();
        Some(Self {
            since: first.begun(),
            early,
            basis: first.basis(clock, hold),
            begins: holding.iter().all(|condition| condition.begins(clock)),
            weak: weak.flatten(),
            easing: easing.flatten(),
        })
    }

    /// Windows says so, and nothing has to be measured.
    pub(super) fn reported(since: Mono) -> Self {
        Self::certain(since, Basis::Reported)
    }

    /// It was followed for this many seconds in another way than with a condition.
    pub(super) fn measured(since: Mono, s: u32) -> Self {
        Self::certain(since, Basis::Measured { s, of: None })
    }

    fn certain(since: Mono, basis: Basis) -> Self {
        Self {
            since,
            early: false,
            basis,
            begins: false,
            weak: None,
            easing: None,
        }
    }

    /// The same for something that had to last for a while first.
    pub(super) fn or_reported(mut self) -> Self {
        if !self.early {
            self.basis = Basis::Reported;
        }
        self
    }

    /// It began to count in this frame, so nothing was said about it before.
    pub(super) fn begins(&self) -> bool {
        self.begins
    }

    /// What it says is getting better, so the sentence stays as it is.
    pub(super) fn eases(&self) -> bool {
        self.easing.is_some()
    }

    /// It still counts, but what it says was true a moment ago and is not any more.
    pub(super) fn is_over(&self, limits: &States) -> bool {
        let time = seconds(limits.ended_s);
        self.easing.is_some_and(|easing| easing >= time)
    }

    /// A reading for the sentence: the mean of the last seconds. When it begins to count, the mean
    /// can still be on the other side of the limit. The newest sample never is.
    ///
    /// If there is none now, the last one stays as long as the finding.
    pub(super) fn number(&self, now: &Now<'_>, minute: &Minute) -> Option<f64> {
        let begins = self.begins && self.weak.is_some();
        let mean = now.recent(minute).filter(|_| !begins);
        mean.or_else(|| minute.last())
    }
}

impl Candidate {
    pub(super) fn new(
        variant: VariantId,
        args: Args,
        severity: f64,
        confidence: f64,
        span: Span,
    ) -> Self {
        Self {
            // Every sentence of a rule has one. The other ones are never a candidate.
            rule: variant.rule().unwrap_or(RuleId::R01),
            variant,
            args,
            subject: None,
            evidence: SmallVec::new(),
            weight: Weight {
                severity,
                confidence,
                relevance: 1.,
            },
            confidence,
            slot: Slot::Headline,
            first: false,
            action: None,
            span,
            proof: None,
            facts: Facts::default(),
        }
    }

    pub(super) fn also(mut self) -> Self {
        self.slot = Slot::Also;
        self
    }

    pub(super) fn about(mut self, now: &Now<'_>, app: &App) -> Self {
        self.subject = Some(app.subject);
        self.weight.relevance = now.relevance(Some(app.subject.group()));
        self
    }

    pub(super) fn opens(mut self, page: ActionId) -> Self {
        self.action = Some(page);
        self
    }

    /// The button asks the app to close instead, if that is allowed.
    pub(super) fn closes(mut self, app: &App, how: ActionId) -> Self {
        if app.can_close() {
            self.action = Some(how);
        }
        self
    }

    pub(super) fn asks_to_close(&self) -> bool {
        matches!(
            self.action,
            Some(ActionId::AskToClose | ActionId::AskToReopen)
        )
    }

    /// In whole tenths, so that no processor rounds it in another way.
    pub(super) fn score(&self) -> u32 {
        let weight = &self.weight;
        // The last term keeps a half from being lost: 42.05 is a little less than that in f64.
        let severity = (weight.severity * 10. + 0.5 + 1e-6).floor() as u32;
        let percent = (weight.confidence * 100. + 0.5).floor() as u32;
        let tenths = (weight.relevance * 10. + 0.5).floor() as u32;
        (severity * percent * tenths + 500) / 1000
    }

    /// `ended`: what it says was true a moment ago. Then no app is asked to close any more.
    pub(super) fn finding(&self, limits: &Rank, ended: bool) -> Finding {
        // The processor and a disk can be busy for a moment without any harm.
        let settled = match (self.rule, self.span.basis) {
            (RuleId::R02 | RuleId::R03, Basis::Measured { s, .. }) => s >= limits.sure_s.into(),
            _ => true,
        };
        Finding {
            rule: self.rule,
            variant: self.variant,
            args: self.args.clone(),
            subject: self.subject,
            evidence: self.evidence.clone(),
            score: self.score() as f32 / 10.,
            confidence: if settled && self.confidence >= limits.high {
                Confidence::High
            } else {
                Confidence::Medium
            },
            slot: self.slot,
            action: self.action.filter(|_| !(ended && self.asks_to_close())),
            since: self.span.since,
        }
    }
}

/// Keeps the sentence and all below it as they were while it gets better. Nobody should read "the
/// processor is 5% busy" as the reason why the PC is slow.
///
/// Between the limit at which it begins and the one at which it ends it can stay for a long time.
/// Then the numbers are those of the moment again, and the reason says that it is better than
/// before. So no number stands on the wrong side of a limit.
///
/// How bad it is always comes from the newest readings, so another finding is not held up.
#[derive(Clone, Debug, Default)]
pub(super) struct Steady {
    kept: Option<Candidate>,
    /// It is between the two limits, and has been for a moment.
    is_better: bool,
    /// Since when it has been past the first one.
    strong: Option<Mono>,
}

impl Steady {
    pub(super) fn hold(&mut self, now: &Now<'_>, live: Option<Candidate>) -> Option<Candidate> {
        let Some(mut live) = live else {
            *self = Self::default();
            return None;
        };
        let span = live.span;
        if self.kept.is_none() && span.eases() && !span.begins() {
            // Nothing was said about it while it was true. Now it is too late.
            return None;
        }
        let (clock, moment) = (now.clock, seconds(now.limits.rank.moment_s));
        if let Some(time) = span.weak {
            self.strong = None;
            self.is_better |= time >= moment;
        } else if clock.since(*self.strong.get_or_insert(clock.now)) >= moment {
            self.is_better = false;
        }
        let waits = span.eases() || (span.weak.is_some() && !self.is_better);
        let Some(kept) = self.kept.as_mut().filter(|_| waits) else {
            if self.is_better
                && !span.early
                && can_ease(live.variant)
                && let Some(proof) = &mut live.proof
            {
                proof.reason = ReasonId::Easing;
                proof.args = Args::default();
            }
            self.kept = Some(live.clone());
            return Some(live);
        };
        let basis = if span.early == kept.span.early {
            kept.span.basis
        } else {
            span.basis
        };
        kept.weight = live.weight;
        kept.facts = live.facts;
        kept.span = Span {
            since: kept.span.since,
            basis,
            ..span
        };
        Some(kept.clone())
    }
}

/// Not what Windows only reports, and not what somebody does who will be ready after a while.
fn can_ease(variant: VariantId) -> bool {
    matches!(
        variant,
        VariantId::MemLowNamed
            | VariantId::MemLowGrowing
            | VariantId::MemLow
            | VariantId::MemCommit
            | VariantId::CpuNamed
            | VariantId::CpuForeground
            | VariantId::CpuMany
            | VariantId::CpuBusy
            | VariantId::CpuDriver
            | VariantId::DiskBusyNamed
            | VariantId::DiskBusyLikely
            | VariantId::DiskBusy
            | VariantId::DiskSlow
            | VariantId::DiskSilent
            | VariantId::ThrottleHeat
            | VariantId::ThrottlePower
            | VariantId::GpuBusy
            | VariantId::GpuBusyGeneric
            | VariantId::GpuMemory
            | VariantId::NetFull
            | VariantId::NetFullNamed
            | VariantId::NetLoss
    )
}

/// Keeps what a rule talks about, such as one of two busy disks, until something else is clearly
/// worse.
#[derive(Clone, Debug)]
pub(super) struct Choice<K>(Option<K>);

impl<K> Default for Choice<K> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: Copy + PartialEq> Choice<K> {
    /// On a tie the first one is taken. What the others measured stands below the sentence too.
    pub(super) fn of(&mut self, limits: &Rank, all: Vec<(K, Candidate)>) -> Option<Candidate> {
        let margin = (limits.margin * 10. + 0.5).floor() as u32;
        let rank = |(key, one): &(K, Candidate)| {
            let kept = if self.0 == Some(*key) { margin } else { 0 };
            (one.slot == Slot::Headline, one.score() + kept)
        };
        let mut best = 0;
        for (place, one) in all.iter().enumerate() {
            if all.get(best).is_some_and(|first| rank(one) > rank(first)) {
                best = place;
            }
        }
        let mut chosen = None;
        let mut others = Vec::new();
        for (place, (key, one)) in all.into_iter().enumerate() {
            if place == best {
                chosen = Some((key, one));
            } else {
                others.extend(one.evidence.into_iter().next());
            }
        }
        self.0 = chosen.as_ref().map(|(key, _)| *key);
        let (_, mut chosen) = chosen?;
        chosen.evidence.extend(others);
        Some(chosen)
    }
}

/// One line of the evidence: a reading, its limit, and how long it has been like this.
pub(super) fn beyond(signal: SignalId, value: Arg, limit: Arg, condition: &Condition) -> Evidence {
    beyond_for(signal, value, limit, condition.seconds())
}

pub(super) fn beyond_for(signal: SignalId, value: Arg, limit: Arg, seconds: u32) -> Evidence {
    Evidence::Limit {
        signal,
        value,
        limit,
        held_s: seconds,
    }
}

/// One line for something that Windows reported or that simply is so. It needs no limit.
pub(super) fn reported(signal: SignalId, times: usize, since: Option<u64>) -> Evidence {
    let seconds = since.unwrap_or(0) / 1000;
    let seconds = seconds.try_into().unwrap_or(u32::MAX);
    beyond_for(signal, count(times), count(1), seconds)
}

/// The apps with the most of something, apart from the one in the sentence.
pub(super) fn largest_apps(
    now: &Now<'_>,
    what: fn(&Amounts) -> Option<f64>,
    arg: impl Fn(f64) -> Arg,
    named: Option<GroupId>,
) -> Vec<Evidence> {
    const COUNT: usize = 3;
    let (Some(sweep), Some(table)) = (now.fresh_apps(), now.frame.apps.get()) else {
        return Vec::new();
    };
    let largest = sweep.largest(what).into_iter();
    largest
        .filter(|(group, amount)| Some(*group) != named && *amount > 0.)
        .filter_map(|(group, amount)| {
            Some(Evidence::App {
                group,
                title: table.group(group)?.title.clone(),
                value: arg(amount),
            })
        })
        .take(COUNT)
        .collect()
}

/// How much an app in a sentence uses: the mean of the last seconds.
pub(super) fn recent_use(now: &Now<'_>, leader: &Leader, what: fn(&Amounts) -> Option<f64>) -> f64 {
    let mean = now.fresh_apps().and_then(|sweep| sweep.of(leader.group));
    let mean = mean.and_then(|one| what(&one.amounts));
    mean.unwrap_or(leader.amount)
}

/// The largest part that one app has of something.
pub(super) fn largest_part(
    now: &Now<'_>,
    what: fn(&Amounts) -> Option<f64>,
    whole: f64,
) -> Option<f64> {
    let uses = now.fresh_apps()?.uses.iter();
    let most = highest(uses.filter_map(|one| what(&one.amounts)))?;
    (whole > 0.).then_some(most / whole)
}

pub(super) fn share(x: f64) -> Arg {
    Arg::Share(ratio(x))
}

pub(super) fn bytes(x: f64) -> Arg {
    Arg::Bytes(x.max(0.) as u64)
}

/// Milliseconds.
pub(super) fn latency(x: f64) -> Arg {
    Arg::Latency(x as f32)
}

/// Bytes per second.
pub(super) fn speed(x: f64) -> Arg {
    Arg::Speed(x as f32)
}

/// Bits per second.
pub(super) fn bits(x: f64) -> Arg {
    Arg::Bits(x as f32)
}

pub(super) fn count(x: usize) -> Arg {
    Arg::Count(x.try_into().unwrap_or(u32::MAX))
}

pub(super) fn processes(sort: Option<Column>) -> ActionId {
    page(Page::Processes, sort, None)
}

pub(super) fn performance(view: PerfView) -> ActionId {
    page(Page::Performance(view), None, None)
}

pub(super) fn page(page: Page, sort: Option<Column>, select: Option<RowRef>) -> ActionId {
    ActionId::OpenPage(PageRef { page, sort, select })
}
