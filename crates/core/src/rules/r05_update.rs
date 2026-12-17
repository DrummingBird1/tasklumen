//! Windows installs updates.

use super::{
    ActionId, ArgName, Args, BarName, Picture, Proof, ReasonId, SettingsLink, VariantId,
    calm::Calm,
    candidate::{Candidate, Span, Steady, reported, share},
    condition::{Condition, Sample},
    reading::{Now, highest},
    track::Clock,
    windows_work::{self, Worker},
};
use crate::model::{Mono, Sig, SignalId, SignalSet, SysEvent};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::CpuTotal,
    SignalId::CpuIdlePrio,
    SignalId::DiskActive,
    SignalId::DiskFixed,
    SignalId::DiskRoles,
    SignalId::SessionLastStart,
    SignalId::UpdateRestartPending,
    SignalId::ProcCpu,
    SignalId::ProcIo,
    SignalId::SvcPids,
    SignalId::EvUpdate,
];

/// What Windows writes into its log when it starts with an update, and when it is done with it or
/// gives up.
const BEGINS: u16 = 43;
const ENDS: [u16; 2] = [19, 20];

/// Two hours.
const LONG_MS: u64 = 2 * 3_600_000;

#[derive(Clone, Debug)]
pub(super) struct UpdateRule {
    /// The user notices how much it uses.
    work: Condition,
    /// Nobody can tell how much it uses. But an update is open, and the PC is busy.
    running: Condition,
    worker: Worker,
    /// Since when Windows has been waiting for a restart.
    restart: Option<Mono>,
    said: Steady,
}

impl UpdateRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            work: Condition::new(start),
            running: Condition::new(start),
            worker: Worker::default(),
            restart: None,
            said: Steady::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>, calm: &Calm) -> Option<Candidate> {
        let limits = &now.limits.r05;
        let open = windows_work::open(now, SignalId::EvUpdate, BEGINS, &ENDS, limits.open_h);
        self.read(now, calm, open.is_some());
        let pending = now.frame.restart_pending == Sig::Value(true);
        self.restart = pending.then(|| self.restart.unwrap_or(now.clock.now));

        let work = self.working(now, open);
        let found = work.or_else(|| self.running(now, open));
        let found = self.said.hold(now, found);
        let Some(since) = self.restart else {
            return found;
        };
        let signal = SignalId::UpdateRestartPending;
        let line = reported(signal, 1, Some(now.clock.since(since)));
        let mut found = found.unwrap_or_else(|| {
            let (severity, confidence) = (limits.restart_severity, limits.restart);
            let span = Span::reported(since);
            Candidate::new(
                VariantId::UpdateRestart,
                Args::default(),
                severity,
                confidence,
                span,
            )
            .opens(ActionId::OpenSettings(SettingsLink::WindowsUpdate))
            .also()
        });
        found.evidence.push(line);
        Some(found)
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        if self.work.wants_more(clock) {
            SignalSet::of(&[SignalId::ProcCpu, SignalId::ProcIo])
        } else {
            SignalSet::EMPTY
        }
    }

    fn read(&mut self, now: &Now<'_>, calm: &Calm, is_open: bool) {
        let limits = &now.limits.r05;
        let part = &now.parts.update;
        let disk = highest(now.windows_disks().filter_map(|disk| disk.between.active));
        let doing = self.worker.read(now, part, disk);
        let sample = now.of_sweep(|_| doing?.test(&limits.work));
        let mean = self.worker.mean(now).test(&limits.work);
        now.tell(&mut self.work, &limits.hold, sample, mean);

        let test = calm.is_outside();
        if windows_work::is_waiting(now, SignalId::EvUpdate) {
            now.tell(&mut self.running, &limits.hold, Sample::Missing, None);
        } else if is_open && part.is_unknown() {
            let sample = Sample::rate(now.cpu.new, test);
            now.tell(&mut self.running, &limits.hold, sample, test);
        } else {
            self.running.stop(now.clock.now);
        }
    }

    fn working(&mut self, now: &Now<'_>, open: Option<&SysEvent>) -> Option<Candidate> {
        let limits = &now.limits.r05;
        let span = Span::of(now.clock, &limits.hold, [&self.work])?;
        let said = self.worker.say(now, &limits.work, &span);
        let variant = match (open.is_some(), said.by_disk) {
            (true, false) => VariantId::UpdateInstalling,
            (true, true) => VariantId::UpdateInstallingDisk,
            (false, false) => VariantId::UpdateMaintenance,
            (false, true) => VariantId::UpdateMaintenanceDisk,
        };
        let confidence = match (open.is_some(), self.worker.likely) {
            (true, false) => limits.installing,
            (true, true) => limits.installing_likely,
            (false, false) => limits.maintenance,
            (false, true) => limits.maintenance_likely,
        };
        let args = Args::from([(ArgName::Pct, share(said.part))]);
        let severity = limits.severity + limits.severity_more * said.worse;
        let mut found = finding(now, variant, args, severity, confidence, span, open);
        let lines = self.worker.evidence(now, &limits.work, &span, &self.work);
        found.evidence.insert_many(0, lines);
        found.facts = self.worker.facts(now);
        if let Some(proof) = &mut found.proof {
            let part = &now.parts.update;
            proof.picture = self
                .worker
                .picture(now, &said, part, BarName::WindowsUpdate);
        }
        Some(found)
    }

    fn running(&self, now: &Now<'_>, open: Option<&SysEvent>) -> Option<Candidate> {
        let limits = &now.limits.r05;
        let span = Span::of(now.clock, &limits.hold, [&self.running])?.or_reported();
        let (severity, confidence) = (limits.running_severity, limits.running);
        let variant = VariantId::UpdateRunning;
        let args = Args::default();
        let mut found = finding(now, variant, args, severity, confidence, span, open);
        found.facts.hidden_in = now.parts.update.shared_by;
        Some(found)
    }
}

fn finding(
    now: &Now<'_>,
    variant: VariantId,
    args: Args,
    severity: f64,
    confidence: f64,
    span: Span,
    open: Option<&SysEvent>,
) -> Candidate {
    let mut found = Candidate::new(variant, args, severity, confidence, span)
        .opens(ActionId::OpenSettings(SettingsLink::WindowsUpdate));
    let age = |event: &SysEvent| now.clock.since(event.at);
    let line = open.map(|event| reported(SignalId::EvUpdate, 1, Some(age(event))));
    found.evidence.extend(line);
    let is_long = !span.early && now.clock.since(span.since) >= LONG_MS;
    found.proof = Some(Proof {
        reason: if is_long {
            ReasonId::UpdateLong
        } else {
            ReasonId::Update
        },
        args: Args::default(),
        second: Some(windows_work::list(now, variant)),
        picture: Picture::None,
    });
    found
}
