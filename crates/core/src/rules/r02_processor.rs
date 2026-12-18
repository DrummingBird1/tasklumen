//! The processor is busy.

use super::{
    ActionId, ArgName, Args, Picture, Proof, ReasonId, VariantId,
    attribution::{App, Lead, Leader, Level},
    below::{self, Lit, Reasons},
    candidate::{
        Candidate, Choice, Span, Steady, beyond, count, largest_apps, performance, processes,
        recent_use, share,
    },
    condition::{Condition, Sample, Test},
    math::lin,
    reading::Now,
    sweep::Sweep,
    thresholds::Processor,
    track::{Clock, Minute},
};
use crate::model::{Column, GroupId, Mono, PerfView, SignalId, SignalSet};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::CpuTotal,
    SignalId::CpuInterrupts,
    SignalId::CpuIdlePrio,
    SignalId::ProcCpu,
    SignalId::ProcMaxThreadCpu,
    SignalId::WinFocus,
];

#[derive(Clone, Debug)]
pub(super) struct ProcessorRule {
    load: Condition,
    /// It mostly answers signals of devices.
    driver: Condition,
    /// The app in front needs all of one logical processor.
    thread: Condition,
    focus: Option<GroupId>,
    total: Minute,
    loads: Minute,
    interrupts: Minute,
    /// Of the logical processor with the most of them.
    interrupts_lp: Minute,
    /// The busiest thread of the app in front.
    threads: Minute,
    lead: Lead,
    said: [Steady; 3],
    reasons: [Reasons; 2],
    choice: Choice<SignalId>,
}

impl ProcessorRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            load: Condition::new(start),
            driver: Condition::new(start),
            thread: Condition::new(start),
            focus: None,
            total: Minute::default(),
            loads: Minute::default(),
            interrupts: Minute::default(),
            interrupts_lp: Minute::default(),
            threads: Minute::default(),
            lead: Lead::default(),
            said: Default::default(),
            reasons: Default::default(),
            choice: Choice::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        self.read(now);
        let busy = self.busy(now);
        let driver = self.driver(now);
        let one_core = self.one_core(now);
        let limits = &now.limits.rank;
        let [said_busy, said_driver, said_one_core] = &mut self.said;
        let found = [
            (SignalId::CpuTotal, said_busy.hold(now, busy)),
            (SignalId::CpuInterrupts, said_driver.hold(now, driver)),
            (
                SignalId::ProcMaxThreadCpu,
                said_one_core.hold(now, one_core),
            ),
        ];
        let found = found.into_iter();
        let found = found.filter_map(|(about, one)| Some((about, one?)));
        self.choice.of(limits, found.collect())
    }

    /// The whole processor is affected, and not only one app.
    pub(super) fn counts(&self) -> bool {
        self.load.counts() || self.driver.counts()
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        if self.load.wants_more(clock) {
            SignalSet::of(&[SignalId::ProcCpu, SignalId::ProcIo])
        } else {
            SignalSet::EMPTY
        }
    }

    fn read(&mut self, now: &Now<'_>) {
        let limits = &now.limits.r02;
        let (clock, cpu) = (now.clock, now.cpu);
        for (minute, value) in [
            (&mut self.total, cpu.total),
            (&mut self.loads, cpu.load),
            (&mut self.interrupts, cpu.interrupts),
            (&mut self.interrupts_lp, cpu.interrupts_lp),
        ] {
            minute.add(clock.now, cpu.new, value);
        }

        let load_mean = now.recent(&self.loads);
        let sample = Sample::rate(cpu.new, is_busy(limits, cpu.load));
        let mean = is_busy(limits, load_mean);
        now.tell(&mut self.load, &limits.hold, sample, mean);

        let driver = is_driver(limits, cpu.interrupts, cpu.interrupts_lp);
        let (all, one) = (&self.interrupts, &self.interrupts_lp);
        let mean = is_driver(limits, now.recent(all), now.recent(one));
        let sample = Sample::rate(cpu.new, driver);
        now.tell(&mut self.driver, &limits.hold, sample, mean);

        let focus = now.in_front();
        if focus != self.focus {
            self.focus = focus;
            self.thread.stop(clock.now);
            self.threads.clear();
        }
        if let Some(focus) = focus {
            if let Some(sweep) = now.sweep() {
                let thread = sweep.of(focus).and_then(|it| it.amounts.thread);
                self.threads.add(clock.now, Some(sweep.from), thread);
            }
            let sample = now.of_sweep(|sweep| {
                let thread = sweep.of(focus)?.amounts.thread;
                is_one_core(limits, thread, sweep.load)
            });
            let mean = is_one_core(limits, now.recent(&self.threads), load_mean);
            now.tell(&mut self.thread, &limits.hold, sample, mean);
        }

        if let Some(sweep) = now.sweep() {
            self.lead.add(sweep.turn(), leader(now, sweep));
        }
    }

    fn busy(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r02;
        let span = Span::of(now.clock, &limits.hold, [&self.load])?;
        let total = span.number(now, &self.total)?;
        let load = now.recent(&self.loads).unwrap_or(limits.load);
        let severity = limits.severity + limits.severity_more * lin(load, limits.load, 1.);

        let who = self.lead.who(now, &limits.hold, span.early);
        // The processes are often read less often than the whole. An older reading can be higher
        // than all that is used now.
        let uses = who.as_ref().map(|(_, leader)| {
            let uses = recent_use(now, leader, |amounts| amounts.cpu);
            uses.min(total)
        });
        let (variant, args) = match (who.as_ref().zip(uses), crowd(now)) {
            (Some(((app, _), uses)), _) => {
                let in_front = now.in_front() == Some(app.subject.group());
                let app = (ArgName::App, app.arg());
                let part = (ArgName::Share, share(uses));
                if in_front {
                    (VariantId::CpuForeground, Args::from([app, part]))
                } else {
                    let total = (ArgName::Pct, share(total));
                    (VariantId::CpuNamed, Args::from([total, app, part]))
                }
            }
            (None, Some(apps)) => {
                let args = [(ArgName::Pct, share(total)), (ArgName::Count, count(apps))];
                (VariantId::CpuMany, Args::from(args))
            }
            (None, None) => {
                let args = [(ArgName::Pct, share(total))];
                (VariantId::CpuBusy, Args::from(args))
            }
        };
        let list = processes(Some(Column::Cpu));
        let mut found =
            Candidate::new(variant, args, severity, limits.confidence, span).opens(list);
        if let Some((app, _)) = &who {
            found = found.about(now, app);
            if variant == VariantId::CpuNamed {
                found = found.closes(app, ActionId::AskToClose);
            }
        }
        let measured = beyond(
            SignalId::CpuTotal,
            share(total),
            share(limits.load),
            &self.load,
        );
        found.evidence.push(measured);
        let named = who.as_ref().map(|(app, _)| app.subject.group());
        let apps = largest_apps(now, |amounts| amounts.cpu, share, named);
        found.evidence.extend(apps);

        let is_most = uses.is_some_and(|uses| {
            const CLEARLY: f64 = 0.55;
            uses >= CLEARLY * total
        });
        let rows = [
            (ReasonId::CpuForeground, variant == VariantId::CpuForeground),
            (ReasonId::CpuMost, variant == VariantId::CpuNamed && is_most),
            (ReasonId::AppUnknown, variant == VariantId::CpuBusy),
        ];
        let [reasons, _] = &mut self.reasons;
        found.proof = Some(Proof {
            reason: reasons.choose(now, variant, &rows, ReasonId::CpuBusy),
            args: Args::default(),
            second: Some(if found.asks_to_close() {
                list
            } else {
                performance(PerfView::Cpu)
            }),
            picture: if variant == VariantId::CpuBusy {
                Picture::None
            } else {
                let lit = named.zip(uses);
                let lit = lit.map(|(group, uses)| Lit::app(group, uses));
                below::apps_on_processor(now, Some(total), lit)
            },
        });
        Some(found)
    }

    fn driver(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r02;
        let span = Span::of(now.clock, &limits.hold, [&self.driver])?;
        let variant = VariantId::CpuDriver;
        let (severity, confidence) = (limits.driver_severity, limits.confidence);
        let mut found = Candidate::new(variant, Args::default(), severity, confidence, span)
            .opens(performance(PerfView::Cpu));

        // One device keeps one logical processor busy. Of the whole that can be very little.
        let all = span.number(now, &self.interrupts);
        let one = span.number(now, &self.interrupts_lp);
        let is_one = one.is_some_and(|one| one >= limits.interrupts_lp_exit)
            && all.is_none_or(|all| all < limits.interrupts);
        let rows = [(ReasonId::CpuDriverOne, is_one)];
        let [_, reasons] = &mut self.reasons;
        let reason = reasons.choose(now, variant, &rows, ReasonId::CpuDriver);
        let (value, minute, limit) = if reason == ReasonId::CpuDriverOne {
            (one, &self.interrupts_lp, limits.interrupts_lp)
        } else {
            (all.or(one), &self.interrupts, limits.interrupts)
        };
        let (signal, value) = (SignalId::CpuInterrupts, value?);
        let line = beyond(signal, share(value), share(limit), &self.driver);
        found.evidence.push(line);
        found.proof = Some(Proof {
            reason,
            args: Args::from([(ArgName::Pct, share(value))]),
            second: None,
            picture: below::series(now, signal, minute, share, value, limit),
        });
        Some(found)
    }

    fn one_core(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r02;
        let span = Span::of(now.clock, &limits.hold, [&self.thread])?;
        let focus = self.focus?;
        let app = App::itself(now, focus)?;
        let args = Args::from([(ArgName::App, app.arg())]);
        let (severity, confidence) = (limits.thread_severity, limits.confidence);
        let mut found = Candidate::new(VariantId::CpuOneCore, args, severity, confidence, span)
            .about(now, &app)
            .opens(processes(Some(Column::Cpu)))
            .also();
        let thread = span.number(now, &self.threads)?;
        found.evidence.push(beyond(
            SignalId::ProcMaxThreadCpu,
            share(thread),
            share(limits.thread),
            &self.thread,
        ));
        Some(found)
    }
}

fn is_busy(limits: &Processor, load: Option<f64>) -> Option<Test> {
    load.map(|load| Test::of(load >= limits.load, load < limits.load_exit))
}

/// `all`: the interrupts of the whole processor, `one`: those of the logical processor with the
/// most of them.
fn is_driver(limits: &Processor, all: Option<f64>, one: Option<f64>) -> Option<Test> {
    let many = all.is_some_and(|all| all >= limits.interrupts)
        || one.is_some_and(|one| one >= limits.interrupts_lp);
    let few = all.is_none_or(|all| all < limits.interrupts_exit)
        && one.is_none_or(|one| one < limits.interrupts_lp_exit);
    all.or(one).map(|_| Test::of(many, few))
}

fn is_one_core(limits: &Processor, thread: Option<f64>, load: Option<f64>) -> Option<Test> {
    let (thread, load) = thread.zip(load)?;
    let exit = thread < limits.thread_exit || load >= limits.load;
    Some(Test::of(thread >= limits.thread && !exit, exit))
}

/// The app that makes most of the load.
fn leader(now: &Now<'_>, sweep: &Sweep) -> Option<Leader> {
    let names = &now.limits.names;
    fitting(now, sweep)?;
    let (group, load) = sweep.leader(|amounts| amounts.load, names.ratio)?;
    (load >= names.share * sweep.load?).then_some(Leader {
        group,
        level: Level::Named,
        amount: sweep.of(group)?.amounts.cpu?,
    })
}

/// The use of the whole processor, if the processes together do not use much more than that. Then
/// the two do not describe the same time, and nobody can be blamed.
fn fitting(now: &Now<'_>, sweep: &Sweep) -> Option<f64> {
    let (sum, whole) = sweep.all.cpu.zip(sweep.cpu)?;
    (sum <= now.limits.names.sum_max * whole).then_some(whole)
}

/// How many apps together make most of the load. `None`: nobody knows, or it is only one that
/// cannot be named.
fn crowd(now: &Now<'_>) -> Option<usize> {
    let sweep = now.fresh_apps()?;
    fitting(now, sweep)?;
    let enough = now.limits.r02.many_share * sweep.load?;
    let mut sum = 0.;
    let mut apps = 0;
    for (_, load) in sweep.largest(|amounts| amounts.load) {
        if sum >= enough || load <= 0. {
            break;
        }
        sum += load;
        apps += 1;
    }
    (apps >= 2).then_some(apps)
}
