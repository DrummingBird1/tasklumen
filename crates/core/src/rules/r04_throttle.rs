//! The processor runs at a lower speed, because of heat, power or the battery saver.

use super::{
    ActionId, ArgName, Args, Evidence, Picture, Proof, ReasonId, SettingsLink, VariantId, below,
    candidate::{Candidate, Choice, Span, Steady, beyond, performance, reported, share},
    condition::{Condition, Sample, Test},
    math::{Mean, lin},
    reading::{Now, Seen},
    thresholds::Throttle,
    track::{Minute, Track},
};
use crate::model::{Mono, PerfView, PowerMode, PowerSource, Ratio, SignalId, ThermalSample};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::CpuTotal,
    SignalId::CpuLimit,
    SignalId::ThermalLimit,
    SignalId::ThermalReason,
    SignalId::PowerMode,
    SignalId::PowerSource,
    SignalId::EvFwLimit,
    SignalId::EvThermal,
];

#[derive(Clone, Debug)]
pub(super) struct ThrottleRule {
    slowed: Condition,
    saver: Condition,
    /// The speed that is allowed, as a share of the normal one, and which reading said it.
    limit: Option<(f64, SignalId)>,
    seen: Seen,
    limits: Minute,
    /// Whether the PC itself named heat as the reason.
    heat: Track<bool>,
    total: Minute,
    /// The processor since the last reading of the limit.
    cpu: Mean,
    said: [Steady; 2],
    choice: Choice<SignalId>,
}

impl ThrottleRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            slowed: Condition::new(start),
            saver: Condition::new(start),
            limit: None,
            seen: Seen::default(),
            limits: Minute::default(),
            heat: Track::default(),
            total: Minute::default(),
            cpu: Mean::default(),
            said: Default::default(),
            choice: Choice::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        self.read(now);
        let slowed = self.slowed(now);
        let saver = self.saver(now);
        let limits = &now.limits.rank;
        let [said_slowed, said_saver] = &mut self.said;
        let found = [
            (SignalId::CpuLimit, said_slowed.hold(now, slowed)),
            (SignalId::PowerMode, said_saver.hold(now, saver)),
        ];
        let found = found.into_iter();
        let found = found.filter_map(|(about, one)| Some((about, one?)));
        self.choice.of(limits, found.collect())
    }

    pub(super) fn counts(&self) -> bool {
        self.slowed.counts() || self.saver.counts()
    }

    /// The speed that is allowed now, as a share of the normal one.
    pub(super) fn speed(&self, now: &Now<'_>) -> Option<f64> {
        now.recent(&self.limits)
    }

    /// The same while a finding about heat or power counts.
    pub(super) fn slowed_to(&self, now: &Now<'_>) -> Option<f64> {
        self.speed(now).filter(|_| self.slowed.counts())
    }

    fn read(&mut self, now: &Now<'_>) {
        let limits = &now.limits.r04;
        let (clock, cpu) = (now.clock, now.cpu);
        self.total.add(clock.now, cpu.new, cpu.total);
        if let (Some(from), Some(total)) = (cpu.new, cpu.total) {
            self.cpu.add(total, clock.since(from));
        }

        let thermal = now.frame.thermal;
        let power = now.frame.cpu.get().map(|cpu| cpu.limit);
        let read_at = power.map_or(thermal.at, |power| power.at.max(thermal.at));
        let new = self.seen.again(read_at, clock);
        if let Some(from) = new {
            let share = |limit: Ratio| f64::from(limit.get());
            let heat = thermal.get().and_then(|it| it.limit.into_value());
            let heat = heat.map(|limit| (share(limit), SignalId::ThermalLimit));
            let power = power.and_then(|it| it.val.into_value());
            let power = power.map(|limit| (share(limit), SignalId::CpuLimit));
            self.limit = match (heat, power) {
                (Some(heat), Some(power)) if power.0 < heat.0 => Some(power),
                (heat, power) => heat.or(power),
            };
            let reason = thermal.get().and_then(|it| it.reason.into_value());
            let is_heat = reason.is_some_and(|reason| reason & ThermalSample::HEAT != 0);
            let keep = limits.hold.enter_window();
            self.heat.push(from, clock.now, is_heat, keep);
        }
        self.limits
            .add(clock.now, new, self.limit.map(|(limit, _)| limit));
        let work = new.and_then(|_| self.cpu.take());
        let limit = self.limit.map(|(limit, _)| limit);
        let sample = match new {
            // Between two readings of the limit there is nothing to say.
            None if limit.is_some() => Sample::Nothing,
            _ => Sample::rate(new, is_slowed(limits, limit, work)),
        };
        let work_mean = now.recent(&self.total);
        let limit_mean = now.recent(&self.limits);
        let mean = match is_slowed(limits, limit_mean, work_mean) {
            // Less work does not cool anything yet.
            Some(Test::Between) if limit_mean.is_some_and(|it| it <= limits.limit) => {
                Some(Test::Enter)
            }
            mean => mean,
        };
        now.tell(&mut self.slowed, &limits.hold, sample, mean);

        let mode = now.frame.power.get().and_then(|it| it.mode.into_value());
        if mode.is_some_and(|mode| mode != PowerMode::Saver) {
            self.saver.stop(clock.now);
        } else {
            let sample = Sample::rate(cpu.new, works(limits, mode.and(cpu.total)));
            let mean = works(limits, mode.and(work_mean));
            now.tell(&mut self.saver, &limits.hold, sample, mean);
        }
    }

    fn slowed(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r04;
        let span = Span::of(now.clock, &limits.hold, [&self.slowed])?;
        let (_, source) = self.limit?;
        let limit = span.number(now, &self.limits)?;
        let window = limits.hold.enter_window();
        let is_hot = self.heat.time(true, now.clock.now, window) > 0;
        let mode = now.frame.power.get().and_then(|it| it.mode.into_value());
        if !is_hot && mode == Some(PowerMode::Saver) {
            // It explains the low speed, and has a sentence of its own.
            return None;
        }
        let variant = if is_hot {
            VariantId::ThrottleHeat
        } else {
            VariantId::ThrottlePower
        };
        let args = Args::from([(ArgName::Pct, share(limit))]);
        let worse = lin(limit, limits.limit, limits.limit_worst);
        let severity = limits.severity + limits.severity_more * worse;
        let speed = performance(PerfView::Cpu);
        let mut found = Candidate::new(variant, args, severity, limits.confidence, span)
            .opens(if is_hot { ActionId::CoolingHelp } else { speed });
        let line = beyond(source, share(limit), share(limits.limit), &self.slowed);
        found.evidence.push(line);
        found.evidence.extend(self.work(now, &self.slowed));
        found.evidence.extend(reports(now));
        found.proof = Some(Proof {
            reason: if is_hot {
                ReasonId::ThrottleHeat
            } else {
                match now.frame.power.get().and_then(|it| it.source.into_value()) {
                    Some(source) if !source.on_ac => ReasonId::ThrottlePowerBattery,
                    Some(source) if source.battery.is_some() => ReasonId::ThrottlePower,
                    _ => ReasonId::ThrottlePowerDesktop,
                }
            },
            args: Args::default(),
            second: Some(if is_hot {
                speed
            } else {
                ActionId::OpenSettings(SettingsLink::PowerSleep)
            }),
            picture: below::series(now, source, &self.limits, share, limit, 1.),
        });
        Some(found)
    }

    fn saver(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r04;
        let span = Span::of(now.clock, &limits.hold, [&self.saver])?.or_reported();
        let source: Option<PowerSource> =
            now.frame.power.get().and_then(|it| it.source.into_value());
        let battery = source.and_then(|source| source.battery);
        let (severity, confidence) = (limits.saver_severity, limits.saver_confidence);
        let variant = VariantId::ThrottleSaver;
        // The page for the battery exists only where there is one.
        let settings = ActionId::OpenSettings(match battery {
            Some(_) => SettingsLink::BatterySaver,
            None => SettingsLink::PowerSleep,
        });
        let level = battery.and_then(|level| level.into_value());
        let mut found =
            Candidate::new(variant, Args::default(), severity, confidence, span).opens(settings);
        found.evidence.extend(self.work(now, &self.saver));
        found.proof = Some(Proof {
            reason: match level {
                Some(_) => ReasonId::ThrottleSaver,
                None => ReasonId::ThrottleSaverOn,
            },
            args: level.map_or_else(Args::default, |level| {
                Args::from([(ArgName::Pct, super::Arg::Share(level))])
            }),
            second: Some(performance(PerfView::Cpu)),
            picture: Picture::None,
        });
        Some(found)
    }

    fn work(&self, now: &Now<'_>, condition: &Condition) -> Option<Evidence> {
        let (work, limit) = (now.recent(&self.total)?, now.limits.r04.cpu);
        Some(beyond(
            SignalId::CpuTotal,
            share(work),
            share(limit),
            condition,
        ))
    }
}

/// `limit`: the speed that is allowed, `work`: the use of the processor.
fn is_slowed(limits: &Throttle, limit: Option<f64>, work: Option<f64>) -> Option<Test> {
    if limit? > limits.limit_exit {
        return Some(Test::Exit);
    }
    let enter = limit? <= limits.limit && work? >= limits.cpu;
    Some(Test::of(enter, work? < limits.cpu_exit))
}

fn works(limits: &Throttle, work: Option<f64>) -> Option<Test> {
    work.map(|work| Test::of(work >= limits.cpu, work < limits.cpu_exit))
}

/// What Windows wrote about it a short time ago. It starts nothing by itself.
fn reports(now: &Now<'_>) -> Vec<Evidence> {
    const RECENT_MS: u64 = 10 * 60_000;
    let of = |signal: SignalId| {
        let events = now.frame.events.iter();
        let recent = events
            .filter(move |event| event.signal == signal && now.clock.since(event.at) <= RECENT_MS);
        let found = recent.count();
        (found > 0).then(|| reported(signal, found, None))
    };
    let found = [SignalId::EvThermal, SignalId::EvFwLimit].map(of);
    found.into_iter().flatten().collect()
}
