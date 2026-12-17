//! Windows Security scans the PC.

use super::{
    ActionId, ArgName, Args, BarName, Picture, Proof, ReasonId, SettingsLink, VariantId,
    calm::Calm,
    candidate::{Candidate, Span, Steady, reported, share},
    condition::{Condition, Sample, Test},
    reading::{Now, highest},
    track::Clock,
    windows_work::{self, Said, Worker},
};
use crate::model::{Mono, SignalId, SignalSet, SysEvent};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::CpuTotal,
    SignalId::CpuIdlePrio,
    SignalId::DiskActive,
    SignalId::SessionLastStart,
    SignalId::ProcCpu,
    SignalId::ProcIo,
    SignalId::SvcPids,
    SignalId::EvDefender,
];

/// What Windows Security writes into its log when a scan starts, and when it is finished or
/// stopped.
const BEGINS: u16 = 1000;
const ENDS: [u16; 2] = [1001, 1002];

#[derive(Clone, Debug)]
pub(super) struct AntivirusRule {
    /// It uses as much as a scan that the user notices.
    scan: Condition,
    /// It uses the processor more than it should without a scan.
    busy: Condition,
    /// Nobody can tell how much it uses. But a scan is open, and the PC is busy.
    plain: Condition,
    worker: Worker,
    said: Steady,
}

impl AntivirusRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            scan: Condition::new(start),
            busy: Condition::new(start),
            plain: Condition::new(start),
            worker: Worker::default(),
            said: Steady::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>, calm: &Calm) -> Option<Candidate> {
        let hours = now.limits.r06.open_h;
        let open = windows_work::open(now, SignalId::EvDefender, BEGINS, &ENDS, hours);
        self.read(now, calm, open.is_some());
        let found = match open {
            Some(event) => self.scanning(now, event).or_else(|| self.plain(now, event)),
            None => self.busy(now),
        };
        self.said.hold(now, found)
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        if self.scan.wants_more(clock) || self.busy.wants_more(clock) {
            SignalSet::of(&[SignalId::ProcCpu, SignalId::ProcIo])
        } else {
            SignalSet::EMPTY
        }
    }

    fn read(&mut self, now: &Now<'_>, calm: &Calm, is_open: bool) {
        let limits = &now.limits.r06;
        let part = &now.parts.security;
        let disk = highest(now.disks.iter().filter_map(|disk| disk.between.active));
        let doing = self.worker.read(now, part, disk);
        // This load counts before a scan begins too, so that the sentence is right at once when
        // one does.
        let sample = now.of_sweep(|_| doing?.test(&limits.work));
        let recent = self.worker.mean(now);
        let mean = recent.test(&limits.work);
        now.tell(&mut self.scan, &limits.hold, sample, mean);

        // A scan explains its load, and that usually ends with it. Only what goes on is news.
        let busy = |load: Option<f64>| {
            let is_much = |load| !is_open && load >= limits.busy_cpu;
            load.map(|load| Test::of(is_much(load), load < limits.busy_cpu_exit))
        };
        let sample = now.of_sweep(|_| busy(doing?.load));
        now.tell(&mut self.busy, &limits.hold, sample, busy(recent.load));

        let test = calm.is_outside();
        if windows_work::is_waiting(now, SignalId::EvDefender) {
            now.tell(&mut self.plain, &limits.hold, Sample::Missing, None);
        } else if is_open && part.is_unknown() {
            let sample = Sample::rate(now.cpu.new, test);
            now.tell(&mut self.plain, &limits.hold, sample, test);
        } else {
            self.plain.stop(now.clock.now);
        }
    }

    fn scanning(&mut self, now: &Now<'_>, open: &SysEvent) -> Option<Candidate> {
        let limits = &now.limits.r06;
        let span = Span::of(now.clock, &limits.hold, [&self.scan])?;
        let said = self.worker.say(now, &limits.work, &span);
        let variant = if said.by_disk {
            VariantId::AvScanDisk
        } else {
            VariantId::AvScan
        };
        let found = self.finding(now, variant, &said, limits.confidence, span, &self.scan);
        Some(with_scan(now, found, open))
    }

    fn busy(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r06;
        let span = Span::of(now.clock, &limits.hold, [&self.busy])?;
        let said = self.worker.say_processor(now, &limits.work, &span);
        let (variant, confidence) = (VariantId::AvBusy, limits.busy_confidence);
        Some(self.finding(now, variant, &said, confidence, span, &self.busy))
    }

    fn finding(
        &self,
        now: &Now<'_>,
        variant: VariantId,
        said: &Said,
        confidence: f64,
        span: Span,
        condition: &Condition,
    ) -> Candidate {
        let limits = &now.limits.r06;
        let args = Args::from([(ArgName::Pct, share(said.part))]);
        let severity = limits.severity + limits.severity_more * said.worse;
        let mut found = Candidate::new(variant, args, severity, confidence, span)
            .opens(ActionId::OpenSettings(SettingsLink::WindowsSecurity));
        let lines = self.worker.evidence(now, &limits.work, &span, condition);
        found.evidence.extend(lines);
        found.facts = self.worker.facts(now);
        found.proof = Some(Proof {
            reason: if variant == VariantId::AvBusy {
                ReasonId::AvBusy
            } else {
                ReasonId::AvScan
            },
            args: Args::default(),
            second: Some(windows_work::list(now, variant)),
            picture: {
                let part = &now.parts.security;
                self.worker
                    .picture(now, said, part, BarName::WindowsSecurity)
            },
        });
        found
    }

    fn plain(&self, now: &Now<'_>, open: &SysEvent) -> Option<Candidate> {
        let limits = &now.limits.r06;
        let span = Span::of(now.clock, &limits.hold, [&self.plain])?.or_reported();
        let (severity, confidence) = (limits.plain_severity, limits.plain_confidence);
        let variant = VariantId::AvScanPlain;
        let mut found = Candidate::new(variant, Args::default(), severity, confidence, span)
            .opens(ActionId::OpenSettings(SettingsLink::WindowsSecurity));
        found.proof = Some(Proof {
            reason: ReasonId::AvScan,
            args: Args::default(),
            second: Some(windows_work::list(now, variant)),
            picture: Picture::None,
        });
        Some(with_scan(now, found, open))
    }
}

fn with_scan(now: &Now<'_>, mut found: Candidate, open: &SysEvent) -> Candidate {
    let age = now.clock.since(open.at);
    let line = reported(SignalId::EvDefender, 1, Some(age));
    found.evidence.push(line);
    found
}
