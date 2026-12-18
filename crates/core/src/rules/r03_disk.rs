//! A disk is busy or slow.

use super::{
    Arg, ArgName, Args, Evidence, Picture, Proof, ReasonId, VariantId,
    attribution::{Lead, Leader, Level},
    below::{self, Lit, Reasons},
    candidate::{
        Candidate, Choice, Facts, Span, Steady, beyond, largest_apps, latency, performance,
        processes, recent_use, share, speed,
    },
    condition::{Condition, Sample, Test},
    math::{lin, seconds},
    reading::{Disk, Now},
    sweep::{Amounts, Sweep},
    thresholds::{self, MB},
    track::{Clock, Minute},
};
use crate::model::{Column, DiskId, GroupId, Mono, PerfView, Sig, SignalId, SignalSet, Why};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::DiskActive,
    SignalId::DiskLatency,
    SignalId::DiskRead,
    SignalId::DiskWrite,
    SignalId::DiskReadOps,
    SignalId::DiskWriteOps,
    SignalId::DiskMedia,
    SignalId::DiskFixed,
    SignalId::DiskRoles,
    SignalId::VolMap,
    SignalId::ProcIo,
    SignalId::ProcDisk,
    SignalId::WinFocus,
];

#[derive(Clone, Debug, Default)]
pub(super) struct DiskRule {
    watches: Vec<Watch>,
    choice: Choice<(DiskId, About)>,
    /// Somebody can tell what each process moves on the disks.
    can_count: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Slow,
    Busy,
}

/// One disk and its memory.
#[derive(Clone, Debug)]
struct Watch {
    id: DiskId,
    busy: Condition,
    /// It needs very long for the few things that it is asked for.
    slow: Condition,
    active: Minute,
    latency: Minute,
    reads: Minute,
    ops: Minute,
    bytes: Minute,
    lead: Lead,
    /// Since when it has been busy without finishing a request.
    stuck: Option<Mono>,
    /// That has been so for long enough to say it instead of the time of a request.
    is_silent: bool,
    /// It was silent before, and then one request finished.
    was_silent: bool,
    said: [Steady; 2],
    reasons: Reasons,
}

/// What a disk does, now or as a mean.
#[derive(Clone, Copy, Debug)]
struct Look {
    active: Option<f64>,
    latency: Option<f64>,
    ops: Option<f64>,
    bytes: Option<f64>,
}

impl DiskRule {
    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        self.can_count = matches!(
            now.frame.signal(SignalId::ProcDisk),
            Sig::Value(()) | Sig::Unavailable(Why::NotSampledYet | Why::Paused)
        );
        self.watches
            .retain(|watch| now.disks.iter().any(|disk| disk.id == watch.id));
        let mut found = Vec::new();
        for disk in now.disks {
            let place = self.watches.iter().position(|watch| watch.id == disk.id);
            let place = place.unwrap_or_else(|| {
                self.watches.push(Watch::new(disk.id, now.clock.before));
                self.watches.len() - 1
            });
            if let Some(watch) = self.watches.get_mut(place) {
                watch.read(now, disk);
                found.extend(watch.find(now, disk));
            }
        }
        // On a tie the first one counts: a slow disk, then the one with Windows on it.
        let on_windows = |id: DiskId| now.windows_disks().any(|disk| disk.id == id);
        found.sort_by_key(|((id, about), _)| (*about != About::Slow, !on_windows(*id)));
        self.choice.of(&now.limits.rank, found)
    }

    pub(super) fn counts(&self, id: DiskId) -> bool {
        let mut watches = self.watches.iter().filter(|watch| watch.id == id);
        watches.any(|watch| watch.busy.counts() || watch.slow.counts())
    }

    /// For how many seconds this disk has been busy without finishing a request, if that is long.
    pub(super) fn silence(&self, now: &Now<'_>, id: DiskId) -> Option<u32> {
        let mut watches = self.watches.iter();
        watches.find(|watch| watch.id == id)?.silence(now)
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        let wants = |watch: &Watch| watch.busy.wants_more(clock) || watch.slow.wants_more(clock);
        if !self.watches.iter().any(wants) {
            return SignalSet::EMPTY;
        }
        let needs = SignalSet::of(&[SignalId::ProcIo]);
        if self.can_count {
            needs.with(SignalId::ProcDisk)
        } else {
            needs
        }
    }
}

impl Watch {
    fn new(id: DiskId, from: Mono) -> Self {
        Self {
            id,
            busy: Condition::new(from),
            slow: Condition::new(from),
            active: Minute::default(),
            latency: Minute::default(),
            reads: Minute::default(),
            ops: Minute::default(),
            bytes: Minute::default(),
            lead: Lead::default(),
            stuck: None,
            is_silent: false,
            was_silent: false,
            said: Default::default(),
            reasons: Reasons::default(),
        }
    }

    fn read(&mut self, now: &Now<'_>, disk: &Disk) {
        let limits = &now.limits.r03;
        let clock = now.clock;
        for (minute, value) in [
            (&mut self.active, disk.active),
            (&mut self.latency, disk.latency),
            (&mut self.reads, disk.reads),
            (&mut self.ops, disk.ops),
            (&mut self.bytes, disk.bytes),
        ] {
            minute.add(clock.now, disk.new, value);
        }
        let look = Look {
            active: disk.active,
            latency: disk.latency,
            ops: disk.ops,
            bytes: disk.bytes,
        };
        let mean = Look {
            active: now.recent(&self.active),
            latency: now.recent(&self.latency),
            ops: now.recent(&self.ops),
            bytes: now.recent(&self.bytes),
        };
        let sample = Sample::rate(disk.new, is_busy(limits, disk.limit, &look));
        let means = is_busy(limits, disk.limit, &mean);
        now.tell(&mut self.busy, &limits.hold, sample, means);
        // Nobody waits for a disk that the PC does not need.
        if disk.matters() {
            let sample = Sample::rate(disk.new, is_slow(limits, &look));
            let means = is_slow(limits, &mean);
            now.tell(&mut self.slow, &limits.slow_hold, sample, means);
        } else {
            self.slow.stop(clock.now);
        }

        self.listen(now, disk);

        let Some(sweep) = now.sweep() else {
            return;
        };
        match sweep.disk.filter(|cadence| cadence.can_name(clock.now)) {
            Some(cadence) => {
                if let Some(turn) = self.lead.turn(clock, cadence) {
                    self.lead.add(turn, leader(now, sweep, disk));
                }
            }
            None => self.lead.add(sweep.turn(), likely_leader(now, sweep, disk)),
        }
    }

    fn listen(&mut self, now: &Now<'_>, disk: &Disk) {
        let limits = &now.limits.r03;
        if let Some(from) = disk.new {
            if disk.is_stuck() {
                self.stuck.get_or_insert(from);
            } else if disk.ops.is_some() {
                self.stuck = None;
            }
        }
        let needed = if self.was_silent {
            limits.silent_again_s
        } else {
            limits.silent_s
        };
        let time = self.stuck.map(|since| now.clock.since(since));
        // Once it is silent it stays so until a request is finished.
        self.is_silent = time.is_some_and(|time| self.is_silent || time >= seconds(needed));
        let counts = self.busy.counts() || self.slow.counts();
        self.was_silent = counts && (self.was_silent || self.is_silent);
    }

    /// For how many seconds it has been busy without finishing a request, if that is long.
    fn silence(&self, now: &Now<'_>) -> Option<u32> {
        let time = now.clock.since(self.stuck?);
        let is_long = time >= seconds(now.limits.r03.silent_s);
        is_long.then(|| (time / 1000).try_into().unwrap_or(u32::MAX))
    }

    /// A slow disk is busy too, and that it is slow says more.
    fn find(&mut self, now: &Now<'_>, disk: &Disk) -> Option<((DiskId, About), Candidate)> {
        let slow = self.slow(now, disk);
        let busy = self.busy(now, disk);
        let [said_slow, said_busy] = &mut self.said;
        let slow = said_slow.hold(now, slow).map(|one| (About::Slow, one));
        let busy = said_busy.hold(now, busy).map(|one| (About::Busy, one));
        let (about, one) = slow.or(busy)?;
        Some(((disk.id, about), one))
    }

    fn slow(&self, now: &Now<'_>, disk: &Disk) -> Option<Candidate> {
        let limits = &now.limits.r03;
        let span = Span::of(now.clock, &limits.slow_hold, [&self.slow])?;
        let waits = span.number(now, &self.latency)?;
        let view = performance(PerfView::Disk(disk.id));
        let silence = self.silence(now).filter(|_| self.is_silent);
        let (variant, args) = match silence {
            Some(_) => (VariantId::DiskSilent, Args::default()),
            None => {
                let args = [(ArgName::Latency, latency(waits))];
                (VariantId::DiskSlow, Args::from(args))
            }
        };
        let severity = limits.slow_severity;
        let confidence = confidence(limits, disk);
        let mut found = Candidate::new(variant, args, severity, confidence, span).opens(view);
        found.weight.relevance = relevance(now, disk);
        let (signal, limit) = (SignalId::DiskLatency, latency(limits.slow_ms));
        let line = beyond(signal, latency(waits), limit, &self.slow);
        found.evidence.push(line);
        let normal = (ArgName::Limit, latency(disk.limit));
        let (reason, args) = match (silence, disk.letter) {
            (Some(time), _) => (
                ReasonId::DiskSilent,
                Args::from([(ArgName::Count, Arg::Count(time))]),
            ),
            (None, Some(letter)) => (
                ReasonId::DiskSlow,
                Args::from([(ArgName::Drive, Arg::Drive(letter)), normal]),
            ),
            (None, None) => (ReasonId::DiskSlowPlain, Args::from([normal])),
        };
        found.proof = Some(Proof {
            reason,
            args,
            second: None,
            picture: self.picture(now, disk, waits),
        });
        Some(found)
    }

    fn busy(&mut self, now: &Now<'_>, disk: &Disk) -> Option<Candidate> {
        let limits = &now.limits.r03;
        let span = Span::of(now.clock, &limits.hold, [&self.busy])?;
        let waits = span.number(now, &self.latency)?;
        let recent = now.recent(&self.latency).unwrap_or(waits);
        let worse = lin(recent / disk.limit, 1., limits.latency_worst);
        let severity = limits.severity + limits.severity_more * worse;
        let confidence = confidence(limits, disk);
        let counted = below::disk_is_counted(now);
        let list = processes(counted.then_some(Column::Disk));

        if !disk.matters() {
            let args = Args::from([(ArgName::Drive, Arg::Drive(disk.letter?))]);
            let severity = severity * limits.other_part;
            let variant = VariantId::DiskBusyOther;
            let mut found = Candidate::new(variant, args, severity, confidence, span)
                .opens(list)
                .also();
            found.weight.relevance = relevance(now, disk);
            found.evidence.extend(self.evidence(now, disk, &span, None));
            return Some(found);
        }

        let who = self.lead.who(now, &limits.hold, span.early);
        let mut lit = None;
        let (variant, args) = match &who {
            Some((app, leader)) => {
                let app = (ArgName::App, app.arg());
                if leader.level == Level::Named {
                    let moves = recent_use(now, leader, |amounts| amounts.disk);
                    lit = Some(Lit::app(leader.group, moves));
                    let speed = (ArgName::Speed, speed(moves));
                    (VariantId::DiskBusyNamed, Args::from([app, speed]))
                } else {
                    (VariantId::DiskBusyLikely, Args::from([app]))
                }
            }
            None => (VariantId::DiskBusy, Args::default()),
        };
        let mut found = Candidate::new(variant, args, severity, confidence, span).opens(list);
        found.subject = who.as_ref().map(|(app, _)| app.subject);
        found.weight.relevance = relevance(now, disk);
        let named = found.subject.map(|subject| subject.group());
        found
            .evidence
            .extend(self.evidence(now, disk, &span, named));
        let likely = variant == VariantId::DiskBusyLikely;
        let silence = self.silence(now);
        let rows = [
            (ReasonId::DiskSilent, silence.is_some()),
            (ReasonId::DiskLikely, likely),
        ];
        let reasons = &mut self.reasons;
        let reason = reasons.choose(now, variant, &rows, ReasonId::DiskWait);
        let args = match silence {
            Some(time) if reason == ReasonId::DiskSilent => {
                Args::from([(ArgName::Count, Arg::Count(time))])
            }
            _ => Args::from([
                (ArgName::Latency, latency(waits)),
                (ArgName::Limit, latency(disk.limit)),
            ]),
        };
        found.proof = Some(Proof {
            reason,
            args,
            second: Some(performance(PerfView::Disk(disk.id))),
            picture: if counted && !likely {
                below::apps_on_disk(now, lit)
            } else {
                self.picture(now, disk, waits)
            },
        });
        found.facts = Facts {
            windows_disk: now.windows_disks().any(|it| it.id == disk.id),
            page_file_disk: now.page_file_disks().any(|it| it.id == disk.id),
            reads: now.recent(&self.reads),
            ..Facts::default()
        };
        Some(found)
    }

    fn picture(&self, now: &Now<'_>, disk: &Disk, waits: f64) -> Picture {
        let signal = SignalId::DiskLatency;
        below::series(now, signal, &self.latency, latency, waits, disk.limit)
    }

    fn evidence(
        &self,
        now: &Now<'_>,
        disk: &Disk,
        span: &Span,
        named: Option<GroupId>,
    ) -> Vec<Evidence> {
        let limits = &now.limits.r03;
        let mut found = Vec::new();
        for (signal, minute, arg, limit) in [
            (
                SignalId::DiskActive,
                &self.active,
                share as fn(f64) -> Arg,
                limits.active,
            ),
            (SignalId::DiskLatency, &self.latency, latency, disk.limit),
        ] {
            let value = span.number(now, minute);
            found.extend(value.map(|value| beyond(signal, arg(value), arg(limit), &self.busy)));
        }
        let what: fn(&Amounts) -> Option<f64> = if below::disk_is_counted(now) {
            |amounts| amounts.disk
        } else {
            |amounts| amounts.io
        };
        found.extend(largest_apps(now, what, speed, named));
        found
    }
}

fn confidence(limits: &thresholds::Disk, disk: &Disk) -> f64 {
    if disk.known_type {
        limits.confidence
    } else {
        limits.confidence_unknown
    }
}

/// The disk that the app in front uses matters most.
fn relevance(now: &Now<'_>, disk: &Disk) -> f64 {
    match disk.roles {
        Some(roles) if roles.focus => now.limits.rank.focus,
        Some(roles) if !roles.any() && now.focus().is_some() => now.limits.rank.elsewhere,
        _ => 1.,
    }
}

/// `limit`: the latency from which this disk is too slow.
fn is_busy(limits: &thresholds::Disk, limit: f64, look: &Look) -> Option<Test> {
    let fast = limits.latency_part_exit * limit;
    let exit = look
        .active
        .is_some_and(|active| active < limits.active_exit)
        || look.latency.is_some_and(|waits| waits < fast);
    if exit {
        return Some(Test::Exit);
    }
    let enter = look.active? >= limits.active && look.latency? >= limit;
    Some(Test::of(enter, false))
}

fn is_slow(limits: &thresholds::Disk, look: &Look) -> Option<Test> {
    let above = |value: Option<f64>, limit: f64| value.is_some_and(|value| value >= limit);
    let below = |value: Option<f64>, limit: f64| value.is_some_and(|value| value < limit);
    let exit = below(look.latency, limits.slow_ms_exit)
        || below(look.active, limits.slow_active_exit)
        || above(look.ops, limits.slow_ops_exit)
        || above(look.bytes, limits.slow_mb_exit * MB);
    if exit {
        return Some(Test::Exit);
    }
    let enter = look.latency? >= limits.slow_ms
        && look.active? >= limits.slow_active
        && look.ops? <= limits.slow_ops
        && look.bytes? < limits.slow_mb * MB;
    Some(Test::of(enter, false))
}

/// The app that really moves most on the disks.
fn leader(now: &Now<'_>, sweep: &Sweep, disk: &Disk) -> Option<Leader> {
    let names = &now.limits.names;
    let whole = sweep.all.disk?;
    let (group, amount) = sweep.leader(|amounts| amounts.disk, names.ratio)?;
    if amount < names.share * whole || is_windows_itself(now, whole, sweep.system.disk) {
        return None;
    }
    // Windows counts for each process, but not for each disk of it.
    let all: Option<f64> = now.disks.iter().map(|disk| disk.between.bytes).sum();
    let here = disk.between.bytes.zip(all);
    let is_here = here.is_some_and(|(here, all)| here >= names.one_disk * all);
    Some(Leader {
        group,
        level: if is_here { Level::Named } else { Level::Likely },
        amount,
    })
}

/// The app that asks Windows for most, if that is about as much as the disk moved.
fn likely_leader(now: &Now<'_>, sweep: &Sweep, disk: &Disk) -> Option<Leader> {
    let names = &now.limits.names;
    let whole = sweep.all.io?;
    let (group, amount) = sweep.leader(|amounts| amounts.io, names.ratio)?;
    if amount < names.likely_share * whole || is_windows_itself(now, whole, sweep.system.io) {
        return None;
    }
    let moved = disk.between.bytes?;
    let fits = names.fit_low * moved <= amount && amount <= names.fit_high * moved;
    fits.then_some(Leader {
        group,
        level: Level::Likely,
        amount,
    })
}

/// Windows writes what it kept in memory, and nobody knows for which app.
fn is_windows_itself(now: &Now<'_>, whole: f64, system: Option<f64>) -> bool {
    system.is_some_and(|system| system >= now.limits.names.share * whole)
}
