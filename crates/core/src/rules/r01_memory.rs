//! The PC is low on memory.

use super::{
    ActionId, ArgName, Args, Evidence, Picture, Proof, ReasonId, VariantId,
    attribution::{Lead, Leader, Level},
    below::{self, Apps, Lit, Reasons},
    candidate::{
        Candidate, Facts, Span, Steady, beyond, bytes, count, largest_apps, page, reported, share,
    },
    condition::{Condition, Sample, Test},
    math::{lin, seconds},
    reading::Now,
    thresholds::Memory,
    track::{Clock, Minute},
};
use crate::model::{Column, Mono, Page, ProcId, SignalId, SignalSet, SysEvent};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::MemTotal,
    SignalId::MemAvailable,
    SignalId::MemCommit,
    SignalId::MemCommitLimit,
    SignalId::MemPageReads,
    SignalId::MemPages,
    SignalId::DiskLatency,
    SignalId::DiskReadOps,
    SignalId::DiskWriteOps,
    SignalId::DiskFixed,
    SignalId::DiskRoles,
    SignalId::ProcWsPrivate,
    SignalId::EvLowCommit,
];

#[derive(Clone, Debug)]
pub(super) struct MemoryRule {
    /// Little is left, and Windows moves memory to the disk and back all the time.
    low: Condition,
    /// So little is left that nothing else has to be true.
    empty: Condition,
    /// Windows can promise hardly any more memory to programs.
    commit: Condition,
    /// The readings say so, and not only a warning of Windows. They last said something else then.
    is_full: bool,
    not_full: Option<Mono>,
    free: Minute,
    paging: Minute,
    /// What is promised to programs, in bytes and as a share of all that can be.
    used: Minute,
    promised: Minute,
    page_reads: Minute,
    lead: Lead,
    said: Steady,
    reasons: Reasons,
}

impl MemoryRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            low: Condition::new(start),
            empty: Condition::new(start),
            commit: Condition::new(start),
            is_full: false,
            not_full: None,
            free: Minute::default(),
            paging: Minute::default(),
            used: Minute::default(),
            promised: Minute::default(),
            page_reads: Minute::default(),
            lead: Lead::default(),
            said: Steady::default(),
            reasons: Reasons::default(),
        }
    }

    /// `growing`: the processes that the rule for growing memory found in this frame.
    pub(super) fn tick(
        &mut self,
        now: &Now<'_>,
        growing: &[(ProcId, Candidate)],
    ) -> Option<Candidate> {
        self.read(now);
        let hold = &now.limits.r01.hold;
        let low = Span::of(now.clock, hold, [&self.low, &self.empty]);
        let commit = Span::of(now.clock, hold, [&self.commit]);
        let found = match (low, commit) {
            (Some(low), commit) if !low.early || commit.is_none_or(|commit| commit.early) => {
                self.little_left(now, low, growing)
            }
            (_, Some(commit)) => Some(self.little_to_promise(now, commit)),
            (_, None) => None,
        };
        self.said.hold(now, found)
    }

    /// Nothing in the last seconds looked like little memory.
    pub(super) fn is_idle(&self) -> bool {
        self.low.is_idle() && self.empty.is_idle() && self.commit.is_idle()
    }

    pub(super) fn counts(&self) -> bool {
        self.low.counts() || self.empty.counts() || self.commit.counts()
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        let conditions = [&self.low, &self.empty, &self.commit];
        if conditions.iter().any(|it| it.wants_more(clock)) {
            SignalSet::of(&[SignalId::ProcWsPrivate])
        } else {
            SignalSet::EMPTY
        }
    }

    fn read(&mut self, now: &Now<'_>) {
        let limits = &now.limits.r01;
        let mem = now.mem;
        for (minute, value) in [
            (&mut self.free, mem.available),
            (&mut self.paging, now.paging),
            (&mut self.used, mem.commit.map(|(used, _)| used)),
            (&mut self.promised, mem.commit.map(|(used, all)| used / all)),
            (&mut self.page_reads, mem.page_reads),
        ] {
            minute.add(now.clock.now, mem.new, value);
        }
        let free = mem.available.zip(mem.installed);
        let free_mean = now.recent(&self.free).zip(mem.installed);
        let test = is_low(limits, free, now.paging);
        let mean = is_low(limits, free_mean, now.recent(&self.paging));
        let sample = Sample::rate(mem.new, test);
        now.tell(&mut self.low, &limits.hold, sample, mean);

        let sample = Sample::level(mem.new, is_empty(limits, free));
        let mean = is_empty(limits, free_mean);
        now.tell(&mut self.empty, &limits.hold, sample, mean);

        let promised = mem.commit.map(|(used, all)| used / all);
        let promised_mean = now.recent(&self.promised);
        self.look_if_full(now, promised_mean);
        let is_warned = warnings(now).next().is_some();
        let sample = Sample::level(mem.new, is_promised(limits, is_warned, promised));
        let mean = is_promised(limits, is_warned, promised_mean);
        now.tell(&mut self.commit, &limits.hold, sample, mean);

        if let Some(sweep) = now.sweep() {
            let names = &now.limits.names;
            let leader = sweep
                .leader(|amounts| amounts.memory, names.ratio)
                .zip(mem.installed)
                .filter(|((_, amount), installed)| *amount >= names.memory_share * installed)
                .map(|((group, amount), _)| Leader {
                    group,
                    level: Level::Named,
                    amount,
                });
            self.lead.add(sweep.turn(), leader);
        }
    }

    /// A value close to one limit must not make the sentence change all the time between what was
    /// read and what Windows reported.
    fn look_if_full(&mut self, now: &Now<'_>, promised: Option<f64>) {
        let (limits, clock) = (&now.limits.r01, now.clock);
        let Some(promised) = promised else {
            return;
        };
        if promised >= limits.commit {
            self.is_full = true;
        }
        self.not_full = (promised < limits.commit_exit).then(|| self.not_full.unwrap_or(clock.now));
        let moment = seconds(now.limits.rank.moment_s);
        if self
            .not_full
            .is_some_and(|since| clock.since(since) >= moment)
        {
            self.is_full = false;
        }
    }

    fn severity(&self, now: &Now<'_>, early: bool) -> f64 {
        let limits = &now.limits.r01;
        let counts = |condition: &Condition| condition.is_active() || (early && condition.counts());
        let term = |value: Option<f64>, from, to| value.map_or(0., |value| lin(value, from, to));
        let left = now.recent(&self.free).zip(now.mem.installed);
        let left = left.map(|(free, installed)| free / installed);
        let mut worst = 0_f64;
        if counts(&self.low) || counts(&self.empty) {
            worst = term(left, limits.low_share, limits.low_share_worst);
        }
        if counts(&self.low) {
            let paging = now.recent(&self.paging);
            worst = worst.max(term(paging, limits.paging, limits.paging_worst));
        }
        if counts(&self.commit) {
            let promised = now.recent(&self.promised);
            worst = worst.max(term(promised, limits.commit, limits.commit_worst));
        }
        limits.severity + limits.severity_more * worst
    }

    fn little_left(
        &mut self,
        now: &Now<'_>,
        span: Span,
        growing: &[(ProcId, Candidate)],
    ) -> Option<Candidate> {
        let limits = &now.limits.r01;
        let installed = now.mem.installed?;
        let is_free = span.number(now, &self.free)?;
        let free = (ArgName::Free, bytes(is_free));
        let total = (ArgName::Total, bytes(installed));
        let limit = (ArgName::Limit, bytes(limits.line(installed)));

        let who = self.lead.who(now, &limits.hold, span.early);
        let group = who.as_ref().map(|(app, _)| app.subject.group());
        let growing = growing.iter().map(|(_, one)| one);
        let growing = growing
            .filter(|one| one.subject.is_some_and(|it| Some(it.group()) == group))
            .max_by_key(|one| one.score());
        let (variant, args) = match (&who, growing) {
            (_, Some(growing)) => {
                let value = |name| Some((name, growing.args.get(name)?.clone()));
                let values = [
                    value(ArgName::App)?,
                    value(ArgName::From)?,
                    value(ArgName::To)?,
                ];
                (VariantId::MemLowGrowing, Args::from(values))
            }
            (Some((app, leader)), None) => {
                let app = (ArgName::App, app.arg());
                let size = (ArgName::Size, bytes(leader.amount));
                let args = Args::from([free.clone(), total.clone(), app, size]);
                (VariantId::MemLowNamed, args)
            }
            (None, None) => {
                let args = Args::from([free.clone(), total.clone()]);
                (VariantId::MemLow, args)
            }
        };
        let severity = self.severity(now, span.early);
        let map = page(Page::MemoryMap, None, None);
        let mut found = Candidate::new(variant, args, severity, limits.confidence, span).opens(map);
        if let Some((app, _)) = &who {
            found = found.about(now, app).closes(app, ActionId::AskToClose);
        }
        found.evidence.extend(self.evidence(now, &span));
        let apps = largest_apps(now, |amounts| amounts.memory, bytes, group);
        found.evidence.extend(apps);

        let (reason, args, picture) = if let Some(growing) = growing {
            let picture = growing.proof.as_ref().map(|proof| proof.picture.clone());
            let args = Args::from([free, total, limit]);
            let picture = picture.unwrap_or(Picture::None);
            (ReasonId::MemLowGrowing, args, picture)
        } else {
            const OFTEN_MS: u64 = 10_000;
            let often = self.page_reads.mean(now.clock.now, OFTEN_MS);
            let often = often.filter(|reads| *reads >= limits.page_reads);
            let often = often.filter(|_| self.low.counts());
            let rows = [(ReasonId::MemPaging, often.is_some())];
            let choose = &mut self.reasons;
            let reason = choose.choose(now, variant, &rows, ReasonId::MemLimit);
            let args = match often {
                Some(often) if reason == ReasonId::MemPaging => {
                    Args::from([(ArgName::Count, count(often as usize)), limit])
                }
                _ => Args::from([limit]),
            };
            let lit = who.as_ref();
            let lit = lit.map(|(_, leader)| Lit::app(leader.group, leader.amount));
            (reason, args, below::apps_in_memory(now, is_free, lit))
        };
        found.proof = Some(Proof {
            reason,
            args,
            second: found.asks_to_close().then_some(map),
            picture,
        });
        found.facts = Facts {
            page_reads: now.recent(&self.page_reads),
            ..Facts::default()
        };
        Some(found)
    }

    fn little_to_promise(&mut self, now: &Now<'_>, span: Span) -> Candidate {
        let limits = &now.limits.r01;
        // Without the readings, only the warning of Windows is left.
        let used = span.number(now, &self.used).zip(now.mem.commit);
        let measured = used.filter(|_| self.is_full);
        let (variant, span) = if measured.is_some() {
            (VariantId::MemCommit, span)
        } else {
            (VariantId::MemCommitEvent, span.or_reported())
        };
        let severity = self.severity(now, span.early);
        let mut found = Candidate::new(variant, Args::default(), severity, limits.confidence, span)
            .opens(page(Page::MemoryMap, None, None));
        found.evidence.extend(self.evidence(now, &span));
        let apps = largest_apps(now, |amounts| amounts.memory, bytes, None);
        found.evidence.extend(apps);
        found.proof = Some(match measured {
            Some((used, (_, all))) => Proof {
                reason: ReasonId::MemCommit,
                args: Args::from([(ArgName::Size, bytes(used)), (ArgName::Total, bytes(all))]),
                second: None,
                picture: below::apps(
                    now,
                    Apps {
                        by: Column::Commit,
                        used: Some(used),
                        free: Some((all - used).max(0.)),
                        lit: None,
                    },
                ),
            },
            None => Proof {
                reason: ReasonId::MemCommitEvent,
                args: Args::default(),
                second: None,
                picture: Picture::None,
            },
        });
        found
    }

    fn evidence(&self, now: &Now<'_>, span: &Span) -> Vec<Evidence> {
        let limits = &now.limits.r01;
        let mut found = Vec::new();
        if let Some((free, installed)) = span.number(now, &self.free).zip(now.mem.installed) {
            for (condition, limit) in [
                (&self.low, limits.low(installed)),
                (&self.empty, limits.empty(installed)),
            ] {
                if condition.counts() {
                    let (free, limit) = (bytes(free), bytes(limit));
                    found.push(beyond(SignalId::MemAvailable, free, limit, condition));
                }
            }
        }
        let paging = span.number(now, &self.paging);
        if let Some(paging) = paging.filter(|_| self.low.counts()) {
            let (value, limit) = (share(paging), share(limits.paging));
            found.push(beyond(SignalId::MemPages, value, limit, &self.low));
        }
        if self.commit.counts() {
            if let Some((used, (_, all))) = span.number(now, &self.used).zip(now.mem.commit) {
                let (value, limit) = (bytes(used), bytes(limits.commit * all));
                found.push(beyond(SignalId::MemCommit, value, limit, &self.commit));
            }
            let warnings = warnings(now).count();
            if warnings > 0 {
                found.push(reported(SignalId::EvLowCommit, warnings, None));
            }
        }
        found
    }
}

/// `memory`: how much is free, and how much there is.
fn is_low(limits: &Memory, memory: Option<(f64, f64)>, paging: Option<f64>) -> Option<Test> {
    let (free, installed) = memory?;
    let rests = paging.is_some_and(|paging| paging < limits.paging_exit);
    if rests || free > limits.low_exit(installed) {
        return Some(Test::Exit);
    }
    let enter = free < limits.low(installed) && paging? > limits.paging;
    Some(Test::of(enter, false))
}

fn is_empty(limits: &Memory, memory: Option<(f64, f64)>) -> Option<Test> {
    let (free, installed) = memory?;
    Some(Test::of(
        free < limits.empty(installed),
        free > limits.empty_exit(installed),
    ))
}

fn is_promised(limits: &Memory, is_warned: bool, promised: Option<f64>) -> Option<Test> {
    if is_warned {
        return Some(Test::Enter);
    }
    let promised = promised?;
    Some(Test::of(
        promised >= limits.commit,
        promised < limits.commit_exit,
    ))
}

/// What Windows itself said about it a short time ago.
fn warnings<'a>(now: &'a Now<'_>) -> impl Iterator<Item = &'a SysEvent> {
    let counts = seconds(now.limits.r01.commit_event_s);
    let events = now.frame.events.iter();
    events.filter(move |event| {
        event.signal == SignalId::EvLowCommit && now.clock.since(event.at) <= counts
    })
}
