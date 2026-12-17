//! The PC is still starting up.

use super::{
    Arg, ArgName, Args, Picture, Proof, ReasonId, VariantId, below,
    candidate::{Candidate, Facts, Span, Steady, beyond, count, largest_part, page, share},
    condition::{Condition, Test},
    math::{lin, seconds},
    reading::{Disk, Now},
    sweep::Sweep,
    thresholds::Startup,
    track::{Clock, Minute},
};
use crate::model::{AppKind, Mono, Page, Sig, SignalId, SignalSet, unix_seconds};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[
    SignalId::CpuTotal,
    SignalId::CpuIdlePrio,
    SignalId::DiskActive,
    SignalId::DiskLatency,
    SignalId::DiskMedia,
    SignalId::DiskFixed,
    SignalId::DiskRoles,
    SignalId::SessionSignin,
    SignalId::ProcCpu,
    SignalId::ProcIo,
    SignalId::ProcStarted,
];

#[derive(Clone, Debug)]
pub(super) struct StartupRule {
    /// When the user signed in, as Windows says and as this engine counts.
    signin: Option<(u64, Option<Mono>)>,
    busy: Condition,
    load: Minute,
    /// The disk with Windows on it.
    active: Minute,
    latency: Minute,
    /// It began because of the disk and not because of the processor.
    by_disk: bool,
    /// How many apps open, when there were last enough of them.
    apps: usize,
    said: Steady,
}

/// What the apps do that started after the user signed in. Shares are from 0 to 1.
#[derive(Clone, Copy, Debug)]
struct Look {
    load: Option<f64>,
    /// Their parts of the load and of everything that is read and written.
    load_part: Option<f64>,
    io_part: Option<f64>,
    apps: usize,
}

/// How busy the disk is, and whether it answers slowly enough for that to matter.
#[derive(Clone, Copy, Debug, Default)]
struct DiskLook {
    active: Option<f64>,
    waits: Option<bool>,
}

impl StartupRule {
    pub(super) fn new(start: Mono) -> Self {
        Self {
            signin: None,
            busy: Condition::new(start),
            load: Minute::default(),
            active: Minute::default(),
            latency: Minute::default(),
            by_disk: false,
            apps: 0,
            said: Steady::default(),
        }
    }

    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r09;
        let (started, signin) = self.signin(now)?;
        let age = now.clock.since(signin);
        if age >= seconds(limits.ends_s) {
            self.busy.stop(now.clock.now);
            return None;
        }
        self.read(now, started, age);
        let found = self.find(now, age);
        self.said.hold(now, found)
    }

    /// Which of the two made it begin.
    pub(super) fn counts(&self) -> Option<bool> {
        self.busy.counts().then_some(self.by_disk)
    }

    pub(super) fn needs(&self, clock: Clock) -> SignalSet {
        if self.busy.wants_more(clock) {
            SignalSet::of(&[SignalId::ProcCpu, SignalId::ProcIo])
        } else {
            SignalSet::EMPTY
        }
    }

    /// The calendar time is read once. Then a clock that Windows sets right changes nothing.
    fn signin(&mut self, now: &Now<'_>) -> Option<(u64, Mono)> {
        let Sig::Value(started) = now.frame.signin else {
            return None;
        };
        if self.signin.is_none_or(|(before, _)| before != started) {
            /// Clocks are not more exact than this.
            const ABOUT_S: i64 = 60;
            let age = now.frame.unix_s - unix_seconds(started);
            let known = age >= -ABOUT_S;
            let age = u64::try_from(age).unwrap_or(0) * 1000;
            let at = Mono(now.clock.now.0.saturating_sub(age));
            self.signin = Some((started, known.then_some(at)));
        }
        let (started, at) = self.signin?;
        Some((started, at?))
    }

    fn read(&mut self, now: &Now<'_>, started: u64, age: u64) {
        let limits = &now.limits.r09;
        let clock = now.clock;
        self.load.add(clock.now, now.cpu.new, now.cpu.load);
        let busier = |one: &&Disk, other: &&Disk| one.active.partial_cmp(&other.active);
        let disk = now
            .windows_disks()
            .max_by(|one, other| busier(one, other).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(disk) = disk {
            self.active.add(clock.now, disk.new, disk.active);
            self.latency.add(clock.now, disk.new, disk.latency);
        }
        let waits = |disk: &Disk, latency: Option<f64>| {
            latency.map(|latency| latency >= limits.latency_part * disk.limit)
        };
        let between = disk.map_or_else(DiskLook::default, |disk| DiskLook {
            active: disk.between.active,
            waits: waits(disk, disk.between.latency),
        });
        let recent = disk.map_or_else(DiskLook::default, |disk| DiskLook {
            active: now.recent(&self.active),
            waits: waits(disk, now.recent(&self.latency)),
        });
        // After this time nothing new counts as a part of the start, but what has begun goes on.
        let may_begin = age <= seconds(limits.begins_s);
        let look = now.sweep().map(|sweep| Look::of(now, sweep, started));
        let sample = now.of_sweep(|_| self.test(limits, &look?, between, may_begin));
        let means = now.fresh_apps().map(|sweep| Look::of(now, sweep, started));
        let mean = means.and_then(|look| self.test(limits, &look, recent, may_begin));
        if let Some(look) = look {
            if !self.busy.counts() {
                let (by_load, by_disk) = begins(limits, &look, between);
                self.by_disk = by_disk && !by_load;
            }
            if look.apps >= usize::from(limits.apps) {
                self.apps = look.apps;
            }
        }
        now.tell(&mut self.busy, &limits.hold, sample, mean);
    }

    fn test(&self, limits: &Startup, look: &Look, disk: DiskLook, may_begin: bool) -> Option<Test> {
        look.load.or(disk.active)?;
        let (by_load, by_disk) = begins(limits, look, disk);
        let is_low = |value: Option<f64>, limit: f64| value.is_none_or(|value| value < limit);
        let disk_rests = is_low(disk.active, limits.disk_exit) || disk.waits == Some(false);
        let part = if self.by_disk {
            look.io_part
        } else {
            look.load_part
        };
        let exit = (is_low(look.load, limits.load_exit) && disk_rests)
            || part.is_some_and(|part| part < limits.new_share_exit);
        Some(Test::of(may_begin && (by_load || by_disk), exit))
    }

    fn find(&self, now: &Now<'_>, age: u64) -> Option<Candidate> {
        let limits = &now.limits.r09;
        let span = Span::of(now.clock, &limits.hold, [&self.busy])?;
        let args = Args::from([(ArgName::Count, count(self.apps))]);
        let later = lin(age as f64, 0., seconds(limits.begins_s) as f64);
        let severity = limits.severity - limits.severity_less * later;
        let variant = VariantId::StartupBusy;
        let mut found = Candidate::new(variant, args, severity, limits.confidence, span)
            .opens(page(Page::Startup, None, None));
        let active = span.number(now, &self.active);
        let (signal, value, limit) = if self.by_disk {
            (SignalId::DiskActive, active, limits.disk)
        } else {
            let load = span.number(now, &self.load);
            (SignalId::CpuTotal, load, limits.load)
        };
        let line = value.map(|value| beyond(signal, share(value), share(limit), &self.busy));
        found.evidence.extend(line);
        let (apps, least) = (count(self.apps), Arg::Count(limits.apps.into()));
        let line = beyond(SignalId::ProcStarted, apps, least, &self.busy);
        found.evidence.push(line);
        found.proof = Some(Proof {
            reason: ReasonId::Startup,
            args: Args::default(),
            second: None,
            picture: match active {
                Some(active) if self.by_disk => {
                    let signal = SignalId::DiskActive;
                    below::series(now, signal, &self.active, share, active, limits.disk)
                }
                _ if self.by_disk => Picture::None,
                _ => below::apps_on_processor(now, None, None),
            },
        });
        let sweep = now.fresh_apps();
        found.facts = Facts {
            top_load: sweep
                .and_then(|sweep| sweep.load)
                .and_then(|all| largest_part(now, |amounts| amounts.load, all)),
            top_io: sweep
                .and_then(|sweep| sweep.all.io)
                .and_then(|all| largest_part(now, |amounts| amounts.io, all)),
            by_disk: self.by_disk,
            ..Facts::default()
        };
        Some(found)
    }
}

impl Look {
    fn of(now: &Now<'_>, sweep: &Sweep, started: u64) -> Self {
        let limits = &now.limits.r09;
        let table = now.frame.apps.get();
        // Parts of Windows also start now, but nobody would call them apps that open.
        let is_app = |group| {
            let app = table.and_then(|table| table.group(group));
            app.is_some_and(|app| matches!(app.kind, AppKind::App | AppKind::Packaged))
        };
        let part = |mine: Option<f64>, all: Option<f64>| match mine.zip(all) {
            Some((mine, all)) if all > 0. => mine / all,
            _ => 0.,
        };
        let (mut load, mut io, mut apps) = (0., 0., 0);
        for one in sweep.uses.iter().filter(|one| one.start > started) {
            let of_load = part(one.amounts.load, sweep.load);
            let of_io = part(one.amounts.io, sweep.all.io);
            let enough = of_load >= limits.app_share || of_io >= limits.app_share;
            if enough && is_app(one.group) {
                load += of_load;
                io += of_io;
                apps += 1;
            }
        }
        Self {
            load: sweep.load,
            load_part: sweep.all.load.and(sweep.load).map(|_| load),
            io_part: sweep.all.io.map(|_| io),
            apps,
        }
    }
}

/// Whether the processor is busy with them, and whether the disk is.
fn begins(limits: &Startup, look: &Look, disk: DiskLook) -> (bool, bool) {
    let is = |value: Option<f64>, limit: f64| value.is_some_and(|value| value >= limit);
    let enough = look.apps >= usize::from(limits.apps);
    let by_load = is(look.load, limits.load) && is(look.load_part, limits.new_share);
    let by_disk = is(disk.active, limits.disk)
        && disk.waits == Some(true)
        && is(look.io_part, limits.new_share);
    (enough && by_load, enough && by_disk)
}
