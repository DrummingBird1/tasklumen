//! Runs the rules once for each snapshot and decides what to say.

use super::{
    Basis, Finding, Frame, Proof, RuleId, Thresholds, Unsure, Verdict, VerdictState,
    calm::{Calm, Resource, Side},
    devices::{Cause, Devices, Report},
    needs,
    r01_memory::MemoryRule,
    r02_processor::ProcessorRule,
    r03_disk::DiskRule,
    r04_throttle::ThrottleRule,
    r05_update::UpdateRule,
    r06_antivirus::AntivirusRule,
    r07_growth::GrowthRule,
    r08_graphics::GraphicsRule,
    r09_startup::StartupRule,
    r10_space::SpaceRule,
    r11_network::NetworkRule,
    r12_hung::HungRule,
    rank::{Place, Ranking},
    reading::{Now, Reader},
    states::{Signs, States},
    track::Clock,
    unsure::{Doubt, Known},
};
use crate::model::{Mono, PerfView, Sig, SignalId, SignalSet, Why};

/// It starts with no memory of earlier runs. Nothing is read from the history.
#[derive(Clone, Debug)]
pub struct Engine {
    thresholds: Thresholds,
    run: Option<Run>,
    /// When the user last said that the PC feels slow.
    slow: Option<Mono>,
}

impl Engine {
    pub fn new(thresholds: Thresholds) -> Self {
        Self {
            thresholds,
            run: None,
            slow: None,
        }
    }

    pub fn thresholds(&self) -> &Thresholds {
        &self.thresholds
    }

    /// Takes the next frame. It has to get every one, in order.
    pub fn tick(&mut self, frame: &Frame<'_>) -> Verdict {
        let counts = u64::from(self.thresholds.states.slow_s);
        let slow = self.slow.map(|at| frame.now.since(at).as_secs());
        let feels_slow = slow.is_some_and(|seconds| seconds < counts);
        let run = self.run.get_or_insert_with(|| Run::new(frame.now));
        run.tick(frame, &self.thresholds, feels_slow)
    }

    /// The PC slept. What was true before says little about now, so it starts again.
    pub fn resumed(&mut self, at: Mono) {
        let mut run = Run::new(at);
        if let Some(before) = self.run.take() {
            // Memory that grows over hours goes on growing. And a network that is gone now was
            // there before.
            run.growth = before.growth;
            run.network.was_online = before.network.was_online;
        }
        self.run = Some(run);
    }

    /// The user pressed "It still feels slow".
    pub fn user_says_slow(&mut self, at: Mono) {
        self.slow = Some(at);
    }

    /// What a rule wants more often, because it has to decide quickly and waits for more readings.
    /// Empty most of the time.
    pub fn needs(&self) -> SignalSet {
        self.run.as_ref().map_or(SignalSet::EMPTY, |run| run.needs)
    }
}

/// Everything that is known since the first frame, or since the PC woke up.
#[derive(Clone, Debug)]
struct Run {
    start: Mono,
    before: Mono,
    reader: Reader,
    memory: MemoryRule,
    processor: ProcessorRule,
    disk: DiskRule,
    throttle: ThrottleRule,
    update: UpdateRule,
    antivirus: AntivirusRule,
    growth: GrowthRule,
    graphics: GraphicsRule,
    startup: StartupRule,
    space: SpaceRule,
    network: NetworkRule,
    hung: HungRule,
    calm: Calm,
    ranking: Ranking,
    states: States,
    doubt: Doubt,
    devices: Devices,
    needs: SignalSet,
}

impl Run {
    fn new(start: Mono) -> Self {
        Self {
            start,
            before: start,
            reader: Reader::default(),
            memory: MemoryRule::new(start),
            processor: ProcessorRule::new(start),
            disk: DiskRule::default(),
            throttle: ThrottleRule::new(start),
            update: UpdateRule::new(start),
            antivirus: AntivirusRule::new(start),
            growth: GrowthRule::default(),
            graphics: GraphicsRule::default(),
            startup: StartupRule::new(start),
            space: SpaceRule::default(),
            network: NetworkRule::new(start),
            hung: HungRule::default(),
            calm: Calm::new(start),
            ranking: Ranking::default(),
            states: States::new(),
            doubt: Doubt::default(),
            devices: Devices::default(),
            needs: SignalSet::EMPTY,
        }
    }

    fn tick(&mut self, frame: &Frame<'_>, limits: &Thresholds, feels_slow: bool) -> Verdict {
        let clock = Clock {
            start: self.start,
            before: self.before,
            now: frame.now,
        };
        self.before = frame.now;
        let now = self.reader.read(frame, limits, clock);

        let growing = self.growth.tick(&now);
        let memory = self.memory.tick(&now, &growing);
        let growth = self.growth.choose(&now, growing);
        self.calm.read(&now, self.memory.is_idle());
        let found = [
            memory,
            self.processor.tick(&now),
            self.disk.tick(&now),
            self.throttle.tick(&now),
            self.update.tick(&now, &self.calm),
            self.antivirus.tick(&now, &self.calm),
            growth,
            self.graphics.tick(&now),
            self.startup.tick(&now),
            self.space.tick(&now),
            self.network.tick(&now),
            self.hung.tick(&now),
        ];
        self.ranking
            .order(&now, found.into_iter().flatten().collect());

        let finding = self.ranking.headline();
        let signs = Signs {
            finding: finding.map(|place| place.shown.span.early),
            calm: &self.calm,
            feels_slow,
        };
        self.states.decide(clock, &limits.states, &signs);

        self.needs = [
            self.memory.needs(clock),
            self.processor.needs(clock),
            self.disk.needs(clock),
            self.update.needs(clock),
            self.antivirus.needs(clock),
            self.graphics.needs(clock),
            self.startup.needs(clock),
            self.network.needs(&now),
        ]
        .into_iter()
        .fold(SignalSet::EMPTY, SignalSet::union);

        let windows_disk = |id| now.windows_disks().any(|disk| disk.id == id);
        let startup = self.startup.counts();
        let devices = self.devices.read(&now, &self.calm, |view| match view {
            PerfView::Cpu => Report {
                is_over: self.processor.counts()
                    || self.throttle.counts()
                    || startup == Some(false),
                cause: self.throttle.slowed_to(&now).map(Cause::Slowed),
            },
            PerfView::Memory => Report {
                is_over: self.memory.counts(),
                cause: None,
            },
            PerfView::Disk(id) => Report {
                is_over: self.disk.counts(id) || (startup == Some(true) && windows_disk(id)),
                cause: self.disk.silence(&now, id).map(Cause::Silent),
            },
            PerfView::Nic(id) if self.network.counts() == Some(id) => Report {
                is_over: true,
                cause: self.network.cause(&now),
            },
            PerfView::Nic(_) => Report::default(),
            PerfView::Gpu(id) => Report {
                is_over: self.graphics.counts(id),
                cause: self.graphics.is_full(id).then_some(Cause::GraphicsMemory),
            },
        });

        let state = self.states.state();
        let missing = missing(&now, &self.calm, state);
        let place = match state {
            VerdictState::Finding => self.ranking.last(),
            _ => None,
        };
        let (basis, proof) = match (state, place) {
            (VerdictState::NotSure(why), _) => {
                let basis = self.states.basis(clock, &limits.states);
                let known = Known {
                    calm: &self.calm,
                    missing: &missing,
                    speed: self.throttle.speed(&now),
                    also: !self.ranking.also().is_empty(),
                };
                (basis, Some(self.doubt.proof(&now, &known, why)))
            }
            (_, Some(place)) => of(place),
            _ => (self.states.basis(clock, &limits.states), None),
        };
        if !matches!(state, VerdictState::NotSure(_)) {
            self.doubt.clear();
        }
        let write = |place: &Place| {
            let shown = &place.shown;
            shown.finding(&limits.rank, place.ended)
        };
        let headline = place.map(write);
        let also = self.ranking.also().iter();
        let also = also.filter(|_| state != VerdictState::Checking).map(write);
        let is_other = |one: &Finding| headline.as_ref().is_none_or(|it| it.rule != one.rule);
        Verdict {
            state,
            early: place.is_some_and(|place| place.shown.span.early),
            ended: place.is_some_and(|place| place.ended),
            basis,
            proof,
            also: also.filter(is_other).collect(),
            missing,
            devices,
            headline,
        }
    }
}

fn of(place: &Place) -> (Option<Basis>, Option<Proof>) {
    (Some(place.shown.span.basis), place.shown.proof.clone())
}

/// The readings that a rule wanted and that will not come by themselves. If nobody can say how the
/// PC is, the ones that everything depends on count for any reason.
fn missing(now: &Now<'_>, calm: &Calm, state: VerdictState) -> Vec<SignalId> {
    let is_unsure = matches!(
        state,
        VerdictState::NotSure(Unsure::Blind | Unsure::Busy | Unsure::Normal)
    );
    let wanted = RuleId::ALL.iter().map(|rule| needs(*rule));
    let wanted = wanted.fold(SignalSet::EMPTY, SignalSet::union);
    // A disk can be busy while nobody knows how long a request takes. Then it says nothing either.
    let half_a_disk = is_unsure && calm.of(Resource::Disk) == Side::Unknown;
    let is_missing = |id: &SignalId| match now.frame.signal(*id) {
        Sig::Value(()) => half_a_disk && *id == SignalId::DiskActive,
        Sig::Unavailable(Why::NotSupported | Why::AccessDenied | Why::SourceFailed) => true,
        Sig::Unavailable(Why::NotSampledYet | Why::NeedsService | Why::Paused) => {
            is_unsure && Verdict::CENTRAL.contains(id)
        }
    };
    wanted.iter().filter(is_missing).collect()
}
