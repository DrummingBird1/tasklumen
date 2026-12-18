//! A graphics card is busy, or its memory is full.

use super::{
    ActionId, ArgName, Args, Evidence, Picture, Proof, ReasonId, VariantId,
    attribution::{Lead, Leader, Level},
    below::{self, Apps, Lit, Reasons},
    candidate::{
        Candidate, Choice, Span, Steady, beyond, bytes, largest_apps, largest_part, performance,
        recent_use, share,
    },
    condition::{Condition, Sample, Test},
    math::lin,
    reading::{New, Now, Seen, highest},
    sweep::Sweep,
    thresholds::{GB, Graphics},
    track::{Clock, Minute},
};
use crate::model::{
    Column, GpuId, GpuKind, GpuSample, GroupId, PerfView, Sig, SignalId, SignalSet,
};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::GpuLoad,
    SignalId::GpuDedicated,
    SignalId::GpuDedicatedTotal,
    SignalId::ProcGpu,
    SignalId::WinFocus,
];

#[derive(Clone, Debug, Default)]
pub(super) struct GraphicsRule {
    seen: Seen,
    cards: Vec<Card>,
    choice: Choice<(GpuId, About)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Full,
    Busy,
}

#[derive(Clone, Debug)]
struct Card {
    id: GpuId,
    busy: Condition,
    full: Condition,
    load: Minute,
    /// The part of its own memory that is in use, and how much that is.
    part: Minute,
    used: Minute,
    lead: Lead,
    /// While it has been busy, the headline has named an app.
    was_named: bool,
    said: [Steady; 2],
    reasons: Reasons,
}

/// The values of one card now.
#[derive(Clone, Copy, Debug)]
struct Look {
    load: Option<f64>,
    /// What is used of its own memory, and how much it has. Cards with little share that of the PC.
    memory: Option<(f64, f64)>,
}

impl GraphicsRule {
    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let new = self.seen.again(now.frame.gpus.at, now.clock);
        let gpus = now.frame.gpus.get();
        let cards = || {
            let all = gpus.into_iter().flatten();
            all.filter(|gpu| gpu.kind == GpuKind::Gpu)
        };
        // If the reading failed, the cards are still there.
        self.cards
            .retain(|card| gpus.is_none() || cards().any(|gpu| gpu.id == card.id));
        for gpu in cards() {
            if !self.cards.iter().any(|card| card.id == gpu.id) {
                self.cards.push(Card::new(gpu.id, now.clock));
            }
        }
        let mut found = Vec::new();
        for card in &mut self.cards {
            let gpu = cards().find(|gpu| gpu.id == card.id);
            let look = gpu.map_or(Look::NOTHING, |gpu| Look::of(gpu, &now.limits.r08));
            let others = cards().filter(|other| other.id != card.id);
            let elsewhere = highest(others.filter_map(load));
            card.read(now, new, &look, elsewhere);
            found.extend(card.find(now, &look, elsewhere.is_some()));
        }
        self.choice.of(&now.limits.rank, found)
    }

    pub(super) fn counts(&self, id: GpuId) -> bool {
        let mut cards = self.cards.iter().filter(|card| card.id == id);
        cards.any(|card| card.busy.counts() || card.full.counts())
    }

    pub(super) fn is_full(&self, id: GpuId) -> bool {
        let mut cards = self.cards.iter();
        cards.any(|card| card.id == id && card.full.counts())
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        // Full memory never names an app.
        if self.cards.iter().any(|card| card.busy.wants_more(clock)) {
            SignalSet::of(&[SignalId::ProcGpu])
        } else {
            SignalSet::EMPTY
        }
    }
}

impl Look {
    const NOTHING: Self = Self {
        load: None,
        memory: None,
    };

    fn of(gpu: &GpuSample, limits: &Graphics) -> Self {
        let bytes = |value: Sig<u64>| value.into_value().map(|value| value as f64);
        let memory = bytes(gpu.dedicated).zip(bytes(gpu.dedicated_total));
        Self {
            load: load(gpu),
            memory: memory.filter(|(_, total)| *total >= limits.memory_least_gb * GB),
        }
    }

    fn part(&self) -> Option<f64> {
        self.memory.map(|(used, total)| used / total)
    }
}

impl Card {
    fn new(id: GpuId, clock: Clock) -> Self {
        Self {
            id,
            busy: Condition::new(clock.before),
            full: Condition::new(clock.before),
            load: Minute::default(),
            part: Minute::default(),
            used: Minute::default(),
            lead: Lead::default(),
            was_named: false,
            said: Default::default(),
            reasons: Reasons::default(),
        }
    }

    /// `elsewhere`: the load of the busiest one of the other cards.
    fn read(&mut self, now: &Now<'_>, new: New, look: &Look, elsewhere: Option<f64>) {
        let limits = &now.limits.r08;
        for (minute, value) in [
            (&mut self.load, look.load),
            (&mut self.part, look.part()),
            (&mut self.used, look.memory.map(|(used, _)| used)),
        ] {
            minute.add(now.clock.now, new, value);
        }
        let test = |load: Option<f64>| {
            load.map(|load| Test::of(load >= limits.load, load < limits.load_exit))
        };
        let sample = Sample::rate(new, test(look.load));
        let mean = test(now.recent(&self.load));
        now.tell(&mut self.busy, &limits.hold, sample, mean);
        let test = |part: Option<f64>| {
            part.map(|part| Test::of(part >= limits.memory, part < limits.memory_exit))
        };
        let sample = Sample::level(new, test(look.part()));
        let mean = test(now.recent(&self.part));
        now.tell(&mut self.full, &limits.hold, sample, mean);

        let cadence = now.sweep().and_then(|sweep| Some((sweep, sweep.gpu?)));
        if let Some((sweep, cadence)) = cadence
            && let Some(turn) = self.lead.turn(now.clock, cadence)
        {
            let leader = look
                .load
                .and_then(|load| leader(now, sweep, load, elsewhere));
            self.lead.add(turn, leader);
        }
    }

    /// `several`: the PC has another card too.
    fn find(
        &mut self,
        now: &Now<'_>,
        look: &Look,
        several: bool,
    ) -> Vec<((GpuId, About), Candidate)> {
        let full = self.full(now, look);
        let busy = self.busy(now, several);
        let [said_full, said_busy] = &mut self.said;
        let found = [
            (About::Full, said_full.hold(now, full)),
            (About::Busy, said_busy.hold(now, busy)),
        ];
        let found = found.into_iter();
        found
            .filter_map(|(about, one)| Some(((self.id, about), one?)))
            .collect()
    }

    fn full(&self, now: &Now<'_>, look: &Look) -> Option<Candidate> {
        let limits = &now.limits.r08;
        let span = Span::of(now.clock, &limits.hold, [&self.full])?;
        let used = span.number(now, &self.used)?;
        let total = match look.memory {
            Some((_, total)) => total,
            None => used / self.part.last().filter(|part| *part > 0.)?,
        };
        let args = Args::from([(ArgName::Size, bytes(used)), (ArgName::Total, bytes(total))]);
        let (severity, confidence) = (limits.memory_severity, limits.confidence);
        let mut found = Candidate::new(VariantId::GpuMemory, args, severity, confidence, span)
            .opens(performance(PerfView::Gpu(self.id)));
        let limit = bytes(limits.memory * total);
        let line = beyond(SignalId::GpuDedicated, bytes(used), limit, &self.full);
        found.evidence.push(line);
        found.proof = Some(Proof {
            reason: ReasonId::GpuMemory,
            args: Args::default(),
            second: None,
            picture: Picture::Full {
                now: bytes(used),
                total: bytes(total),
            },
        });
        Some(found)
    }

    /// Who makes the load decides what is said. A game should use all of the card, so that is only
    /// worth a note, and nothing at all once the user works with something else.
    fn busy(&mut self, now: &Now<'_>, several: bool) -> Option<Candidate> {
        let limits = &now.limits.r08;
        let Some(span) = Span::of(now.clock, &limits.hold, [&self.busy]) else {
            self.was_named = false;
            return None;
        };
        let busy = span.number(now, &self.load)?;
        let pct = (ArgName::Pct, share(busy));
        let who = self.lead.who(now, &limits.hold, span.early);
        let focus = now.focus();
        let group = who.as_ref().map(|(app, _)| app.subject.group());
        let is_own = group.is_some() && group == focus.map(|app| app.group);
        let (variant, args) = match &who {
            Some((app, _)) if is_own => {
                focus.filter(|app| app.in_front)?;
                (VariantId::GpuOwn, Args::from([(ArgName::App, app.arg())]))
            }
            Some((app, _)) => {
                let args = Args::from([pct, (ArgName::App, app.arg())]);
                (VariantId::GpuBusy, args)
            }
            None => (VariantId::GpuBusyGeneric, Args::from([pct])),
        };
        self.was_named |= variant == VariantId::GpuBusy;

        let recent = now.recent(&self.load).unwrap_or(busy);
        let severity = if is_own {
            limits.own_severity
        } else {
            limits.severity + limits.severity_more * lin(recent, limits.load, 1.)
        };
        let view = performance(PerfView::Gpu(self.id));
        let mut found = Candidate::new(variant, args, severity, limits.confidence, span);
        if let Some((app, _)) = &who {
            found = found.about(now, app);
        }
        found.evidence.extend(self.evidence(now, busy, group));
        if is_own {
            return Some(found.also());
        }
        found = found.opens(view);
        if let Some((app, _)) = &who {
            found = found.closes(app, ActionId::AskToClose);
        } else if !self.was_named {
            found = found.also();
        }

        let can_tell = now
            .fresh_apps()
            .is_some_and(|sweep| below::is_fresh(now, sweep.gpu));
        let most = largest_part(now, |amounts| amounts.gpu, busy);
        let no_half = most.is_some_and(|most| most < now.limits.names.share);
        let rows = [
            (ReasonId::AppUnknown, who.is_none() && !can_tell),
            (ReasonId::GpuShared, who.is_none() && can_tell && no_half),
            (ReasonId::GpuBusyOne, several),
        ];
        let reasons = &mut self.reasons;
        found.proof = Some(Proof {
            reason: reasons.choose(now, variant, &rows, ReasonId::GpuBusy),
            args: Args::default(),
            second: found.asks_to_close().then_some(view),
            picture: if can_tell {
                let lit = who.as_ref().map(|(_, leader)| {
                    let uses = recent_use(now, leader, |amounts| amounts.gpu);
                    Lit::app(leader.group, uses)
                });
                below::apps(
                    now,
                    Apps {
                        by: Column::Gpu,
                        used: None,
                        free: None,
                        lit,
                    },
                )
            } else if who.is_some() {
                Picture::None
            } else {
                let signal = SignalId::GpuLoad;
                below::series(now, signal, &self.load, share, busy, limits.load)
            },
        });
        Some(found)
    }

    fn evidence(&self, now: &Now<'_>, busy: f64, named: Option<GroupId>) -> Vec<Evidence> {
        let limit = share(now.limits.r08.load);
        let mut found = vec![beyond(SignalId::GpuLoad, share(busy), limit, &self.busy)];
        let sweep = now.fresh_apps();
        if sweep.is_some_and(|sweep| below::is_fresh(now, sweep.gpu)) {
            found.extend(largest_apps(now, |amounts| amounts.gpu, share, named));
        }
        found
    }
}

fn load(gpu: &GpuSample) -> Option<f64> {
    gpu.load.value().map(|load| f64::from(load.get()))
}

/// The app that uses this card most. Windows counts for each process, but not for each card. So
/// if another card is about as busy, it could be that one.
fn leader(now: &Now<'_>, sweep: &Sweep, load: f64, elsewhere: Option<f64>) -> Option<Leader> {
    let names = &now.limits.names;
    let whole = sweep.all.gpu?;
    let (group, amount) = sweep.leader(|amounts| amounts.gpu, names.ratio)?;
    let is_here =
        amount >= names.share * load && elsewhere.is_none_or(|other| other < names.share * amount);
    (is_here && amount >= names.share * whole).then_some(Leader {
        group,
        level: Level::Named,
        amount,
    })
}
