//! The network is full, loses data, or is not there.

use super::{
    ActionId, ArgName, Args, Evidence, Picture, Proof, ReasonId, SettingsLink, VariantId,
    attribution::{Lead, Leader, Level},
    below::{self, Apps, Lit},
    candidate::{
        Candidate, Choice, Span, Steady, beyond, bits, largest_apps, performance, recent_use,
        reported, share,
    },
    condition::{Condition, Sample, Test},
    devices::Cause,
    math::{Mean, lin},
    reading::{New, Now, Seen},
    sweep::Sweep,
    track::{Clock, Minute},
};
use crate::model::{
    Column, Mono, NicId, NicSample, PerfView, ServiceLink, Sig, SignalId, SignalSet, TcpSample, Why,
};
use std::collections::VecDeque;

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::NicRx,
    SignalId::NicTx,
    SignalId::NicLink,
    SignalId::NicDefault,
    SignalId::TcpSent,
    SignalId::TcpResent,
    SignalId::NetOnline,
    SignalId::ProcNet,
];

/// Nothing is sent to find out how the network is. So the rule sees only what this PC sends and
/// receives anyway.
#[derive(Clone, Debug)]
pub(super) struct NetworkRule {
    adapter: Option<Adapter>,
    nics: Seen,
    net: Seen,
    loss: Condition,
    segments: VecDeque<Segments>,
    lost: Minute,
    offline: Condition,
    /// Without this, a PC that never uses a network would always have a problem with it.
    pub(super) was_online: bool,
    choice: Choice<About>,
    said: Steady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Offline,
    Full,
    Loss,
}

/// The adapter that carries the traffic of the PC. Another one, such as a VPN, would count the
/// same bytes again.
#[derive(Clone, Debug)]
struct Adapter {
    id: NicId,
    full: Condition,
    down: Direction,
    up: Direction,
    lead: Lead,
    /// Bytes per second in both directions since the last reading of each app.
    moved: Mean,
    said: Steady,
}

/// Bits per second.
#[derive(Clone, Debug, Default)]
struct Direction {
    speed: Minute,
    link: f64,
}

#[derive(Clone, Copy, Debug)]
struct Segments {
    at: Mono,
    sent: f64,
    resent: f64,
}

impl NetworkRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            adapter: None,
            nics: Seen::default(),
            net: Seen::default(),
            loss: Condition::new(start),
            segments: VecDeque::new(),
            lost: Minute::default(),
            offline: Condition::patient(start),
            was_online: false,
            choice: Choice::default(),
            said: Steady::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let nics_new = self.nics.again(now.frame.nics.at, now.clock);
        let net_new = self.net.again(now.frame.net.at, now.clock);
        self.read_adapter(now, nics_new);
        self.read_loss(now, net_new);
        self.read_online(now, net_new);
        let limits = &now.limits.rank;
        let loss = self.said.hold(now, self.loss(now));
        let full = self.adapter.as_mut().and_then(|adapter| adapter.full(now));
        let found = [
            (About::Offline, self.offline(now)),
            (About::Full, full),
            (About::Loss, loss),
        ];
        let found = found.into_iter();
        let found = found.filter_map(|(about, one)| Some((about, one?)));
        self.choice.of(limits, found.collect())
    }

    /// The adapter that something is wrong with.
    pub(super) fn counts(&self) -> Option<NicId> {
        let adapter = self.adapter.as_ref()?;
        (adapter.full.counts() || self.loss.counts()).then_some(adapter.id)
    }

    /// What is wrong with it.
    pub(super) fn cause(&self, now: &Now<'_>) -> Option<Cause> {
        let adapter = self.adapter.as_ref()?;
        if adapter.full.counts() {
            let (direction, _) = adapter.fuller(now);
            Some(Cause::NetworkFull {
                speed: now.recent(&direction.speed)?,
                link: direction.link,
            })
        } else if self.loss.counts() {
            self.lost.last().map(Cause::NetworkLoss)
        } else {
            None
        }
    }

    pub(super) fn needs(&self, now: &Now<'_>) -> SignalSet {
        let wants = |adapter: &Adapter| adapter.full.wants_more(now.clock);
        if self.adapter.as_ref().is_some_and(wants) && !lacks_service(now) {
            SignalSet::of(&[SignalId::ProcNet])
        } else {
            SignalSet::EMPTY
        }
    }

    fn read_adapter(&mut self, now: &Now<'_>, new: New) {
        let default = now.frame.net.get().map(|net| net.default_if);
        match default {
            Some(Sig::Value(Some(id))) => {
                if self.adapter.as_ref().is_none_or(|adapter| adapter.id != id) {
                    self.adapter = Some(Adapter::new(id, now.clock));
                }
            }
            Some(Sig::Value(None)) => self.adapter = None,
            // The old answer is the best one.
            _ => {}
        }
        if let Some(adapter) = &mut self.adapter {
            let nics = now.frame.nics.get();
            let nic = nics.and_then(|nics| nics.iter().find(|nic| nic.id == adapter.id));
            adapter.read(now, new, nic);
        }
    }

    /// The share of single seconds jumps a lot, so the sums of half a minute are compared.
    fn read_loss(&mut self, now: &Now<'_>, new: New) {
        const WINDOW_MS: u64 = 30_000;
        let limits = &now.limits.r11;
        let clock = now.clock;
        let tcp = now.frame.net.get().and_then(|net| net.tcp.into_value());
        if let (Some(from), Some(TcpSample { sent, resent })) = (new, tcp) {
            let seconds = clock.since(from) as f64 / 1000.;
            self.segments.push_back(Segments {
                at: clock.now,
                sent: f64::from(sent) * seconds,
                resent: f64::from(resent) * seconds,
            });
        }
        while self
            .segments
            .front()
            .is_some_and(|it| clock.since(it.at) >= WINDOW_MS)
        {
            self.segments.pop_front();
        }
        let mut sums = (0., 0.);
        for it in &self.segments {
            sums = (sums.0 + it.sent + it.resent, sums.1 + it.resent);
        }
        let (all, again) = sums;
        let rate = if all > 0. { again / all } else { 0. };
        self.lost.add(clock.now, new, tcp.map(|_| rate));
        let test = tcp.map(|_| {
            let enough = all >= limits.segments;
            Test::of(
                enough && rate >= limits.loss,
                !enough || rate < limits.loss_exit,
            )
        });
        let sample = Sample::rate(new, test);
        now.tell(&mut self.loss, &limits.hold, sample, test);
    }

    fn read_online(&mut self, now: &Now<'_>, new: New) {
        let online = now.frame.net.get().and_then(|net| net.online.into_value());
        self.was_online |= online == Some(true);
        if self.was_online {
            let test = online.map(|online| Test::of(!online, online));
            let sample = Sample::level(new, test);
            let hold = &now.limits.r11.offline_hold;
            now.tell(&mut self.offline, hold, sample, None);
        }
    }

    fn offline(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r11;
        let span = Span::of(now.clock, &limits.offline_hold, [&self.offline])?.or_reported();
        let (severity, confidence) = (limits.offline_severity, limits.offline_confidence);
        let variant = VariantId::NetOffline;
        let mut found =
            Candidate::new(variant, Args::default(), severity, confidence, span).opens(STATUS);
        let since = now.clock.since(span.since);
        let line = reported(SignalId::NetOnline, 0, Some(since));
        found.evidence.push(line);
        found.proof = Some(Proof {
            reason: ReasonId::NetOffline,
            args: Args::default(),
            second: None,
            picture: Picture::None,
        });
        Some(found)
    }

    fn loss(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r11;
        let span = Span::of(now.clock, &limits.hold, [&self.loss])?;
        let rate = self.lost.last()?;
        let worse = lin(rate, limits.loss, limits.loss_worst);
        let severity = limits.loss_severity + limits.loss_severity_more * worse;
        let args = Args::from([(ArgName::Pct, share(rate))]);
        let (variant, confidence) = (VariantId::NetLoss, limits.loss_confidence);
        let mut found = Candidate::new(variant, args, severity, confidence, span).opens(STATUS);
        let signal = SignalId::TcpResent;
        let line = beyond(signal, share(rate), share(limits.loss), &self.loss);
        found.evidence.push(line);
        let adapter = self.adapter.as_ref().map(|adapter| adapter.id);
        found.proof = Some(Proof {
            reason: ReasonId::NetLoss,
            args: Args::default(),
            second: adapter.map(|id| performance(PerfView::Nic(id))),
            picture: below::series(now, signal, &self.lost, share, rate, limits.loss),
        });
        Some(found)
    }
}

const STATUS: ActionId = ActionId::OpenSettings(SettingsLink::NetworkStatus);

/// Only the optional service can tell what each app sends and receives.
fn lacks_service(now: &Now<'_>) -> bool {
    now.frame.signal(SignalId::ProcNet) == Sig::Unavailable(Why::NeedsService)
}

impl Adapter {
    fn new(id: NicId, clock: Clock) -> Self {
        Self {
            id,
            full: Condition::new(clock.before),
            down: Direction::default(),
            up: Direction::default(),
            lead: Lead::default(),
            moved: Mean::default(),
            said: Steady::default(),
        }
    }

    fn read(&mut self, now: &Now<'_>, new: New, nic: Option<&NicSample>) {
        let limits = &now.limits.r11;
        let clock = now.clock;
        let bytes = |value: Sig<f32>| value.into_value().map(f64::from);
        let down = nic.and_then(|nic| bytes(nic.rx));
        let up = nic.and_then(|nic| bytes(nic.tx));
        if let Some(link) = nic.and_then(|nic| nic.link.into_value()) {
            self.down.link = link.rx as f64;
            self.up.link = link.tx as f64;
        }
        self.down.speed.add(clock.now, new, down.map(to_bits));
        self.up.speed.add(clock.now, new, up.map(to_bits));
        if let (Some(from), Some((down, up))) = (new, down.zip(up)) {
            self.moved.add(down + up, clock.since(from));
        }

        let has_link = nic.is_some_and(|nic| nic.link.value().is_some());
        let parts = [
            self.down.part(down.map(to_bits)),
            self.up.part(up.map(to_bits)),
        ];
        let recent = [
            self.down.part(now.recent(&self.down.speed)),
            self.up.part(now.recent(&self.up.speed)),
        ];
        let test = |parts: [Option<f64>; 2]| {
            let [down, up] = parts;
            let most = down.into_iter().chain(up).reduce(f64::max)?;
            let exit = down.is_some() && up.is_some() && most < limits.link_exit;
            Some(Test::of(most >= limits.link, exit))
        };
        let sample = Sample::rate(new, test(parts).filter(|_| has_link));
        now.tell(&mut self.full, &limits.hold, sample, test(recent));

        let cadence = now.sweep().and_then(|sweep| Some((sweep, sweep.net?)));
        if let Some((sweep, cadence)) = cadence
            && let Some(turn) = self.lead.turn(clock, cadence)
        {
            // In the tray the apps are read more often than the adapter. Then its last reading
            // counts until the next one.
            let moved = self.moved.take().or_else(|| self.moves(now));
            let leader = moved.and_then(|moved| leader(now, sweep, moved));
            self.lead.add(turn, leader);
        }
    }

    /// Bytes per second in both directions.
    fn moves(&self, now: &Now<'_>) -> Option<f64> {
        let down = now.recent(&self.down.speed)?;
        Some(to_bytes(down + now.recent(&self.up.speed)?))
    }

    /// The direction that is used more, for its link.
    fn fuller(&self, now: &Now<'_>) -> (&Direction, SignalId) {
        let part = |one: &Direction| one.part(now.recent(&one.speed)).unwrap_or(0.);
        if part(&self.up) > part(&self.down) {
            (&self.up, SignalId::NicTx)
        } else {
            (&self.down, SignalId::NicRx)
        }
    }

    fn full(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let found = self.find(now);
        self.said.hold(now, found)
    }

    fn find(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r11;
        let span = Span::of(now.clock, &limits.hold, [&self.full])?;
        let (direction, signal) = self.fuller(now);
        let speed = span.number(now, &direction.speed)?;
        let who = self.lead.who(now, &limits.hold, span.early);
        let mut lit = None;
        let (variant, args, confidence) = match &who {
            Some((app, leader)) => {
                let uses = recent_use(now, leader, |amounts| amounts.net);
                lit = Some(Lit::app(leader.group, uses));
                let app = (ArgName::App, app.arg());
                let args = Args::from([app, (ArgName::Speed, bits(to_bits(uses)))]);
                (VariantId::NetFullNamed, args, limits.named_confidence)
            }
            None => (VariantId::NetFull, Args::default(), limits.full_confidence),
        };
        let severity = limits.full_severity;
        let mut found = Candidate::new(variant, args, severity, confidence, span).opens(STATUS);
        if let Some((app, _)) = &who {
            found = found.about(now, app);
        }
        let limit = limits.link * direction.link;
        found
            .evidence
            .push(beyond(signal, bits(speed), bits(limit), &self.full));
        found.evidence.extend(self.apps(now, &found));
        let unknown = who.is_none() && now.frame.service == ServiceLink::NotInstalled;
        found.proof = Some(Proof {
            reason: if unknown {
                ReasonId::NetFullService
            } else {
                ReasonId::NetFull
            },
            args: Args::from([
                (ArgName::Speed, bits(speed)),
                (ArgName::Limit, bits(direction.link)),
            ]),
            second: Some(if unknown {
                ActionId::AboutService
            } else {
                performance(PerfView::Nic(self.id))
            }),
            picture: if who.is_some() {
                below::apps(
                    now,
                    Apps {
                        by: Column::Network,
                        used: self.moves(now),
                        free: None,
                        lit,
                    },
                )
            } else {
                below::series(now, signal, &direction.speed, bits, speed, limit)
            },
        });
        Some(found)
    }

    fn apps(&self, now: &Now<'_>, found: &Candidate) -> Vec<Evidence> {
        let sweep = now.fresh_apps();
        if !sweep.is_some_and(|sweep| below::is_fresh(now, sweep.net)) {
            return Vec::new();
        }
        let named = found.subject.map(|subject| subject.group());
        largest_apps(
            now,
            |amounts| amounts.net,
            |bytes| bits(to_bits(bytes)),
            named,
        )
    }
}

impl Direction {
    /// The part of the link that is used. `None`: Windows gives no speed for the link.
    fn part(&self, speed: Option<f64>) -> Option<f64> {
        speed
            .filter(|_| self.link > 0.)
            .map(|speed| speed / self.link)
    }
}

fn to_bits(bytes: f64) -> f64 {
    bytes * 8.
}

fn to_bytes(bits: f64) -> f64 {
    bits / 8.
}

/// The app that sends and receives most, if all of them together fit what the adapter moved.
/// What an app sends to another one on the same PC is counted too, but never reaches the adapter.
fn leader(now: &Now<'_>, sweep: &Sweep, moved: f64) -> Option<Leader> {
    let names = &now.limits.names;
    let whole = sweep.all.net?;
    let (group, amount) = sweep.leader(|amounts| amounts.net, names.ratio)?;
    let fits = names.fit_low * moved <= whole && whole <= names.fit_high * moved;
    (fits && amount >= names.share * whole).then_some(Leader {
        group,
        level: Level::Named,
        amount,
    })
}
