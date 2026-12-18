//! How much a part of Windows works, such as Windows Update.

use super::{
    ActionId, BarName, Evidence, Picture, VariantId,
    below::{self, Lit},
    candidate::{Facts, Span, beyond, processes, share},
    condition::{Condition, Test},
    math::lin,
    reading::Now,
    thresholds::Work,
    track::Minute,
    windows_parts::Part,
};
use crate::model::{Column, Mono, Sig, SignalId, SysEvent, Why};

/// Its readings of the last minute.
#[derive(Clone, Debug, Default)]
pub(super) struct Worker {
    /// Of the whole processor.
    cpu: Minute,
    /// The same without work below normal priority.
    load: Minute,
    /// Its part of everything that is read and written.
    io: Minute,
    /// Its part of what really goes to the disks and comes from them.
    moved: Minute,
    /// How busy the disk is, with this and everything else.
    disk: Minute,
    /// Most of it comes from a process that is only known by its name and by who started it.
    pub(super) likely: bool,
    /// The sentence is about the disk and not about the processor.
    by_disk: bool,
}

/// What it does now, or did on average in the last seconds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Doing {
    pub(super) load: Option<f64>,
    io: Option<f64>,
    disk: Option<f64>,
}

/// What a sentence says about it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Said {
    pub(super) by_disk: bool,
    /// Its part of the one that the sentence names.
    pub(super) part: f64,
    /// How bad it is, from 0 to 1.
    pub(super) worse: f64,
}

impl Doing {
    /// It uses so much that the user notices it.
    pub(super) fn test(&self, limits: &Work) -> Option<Test> {
        self.load.or(self.io)?;
        let above = |value: Option<f64>, limit: f64| value.is_some_and(|value| value >= limit);
        // What nobody can read does not hold it up.
        let below = |value: Option<f64>, limit: f64| value.is_none_or(|value| value < limit);
        let reads = above(self.io, limits.io) && above(self.disk, limits.disk);
        let rests = below(self.io, limits.io_exit) || below(self.disk, limits.disk_exit);
        Some(Test::of(
            above(self.load, limits.cpu) || reads,
            below(self.load, limits.cpu_exit) && rests,
        ))
    }

    /// How bad it is for the processor and for the disk, from 0 to 1.
    fn terms(&self, limits: &Work) -> (f64, f64) {
        let disk_is_busy = self.disk.is_some_and(|disk| disk >= limits.disk_exit);
        let io = self.io.filter(|_| disk_is_busy);
        let term = |value: Option<f64>, from, to| value.map_or(0., |value| lin(value, from, to));
        (
            term(self.load, limits.cpu, limits.cpu_worst),
            term(io, limits.io, limits.io_worst),
        )
    }
}

impl Worker {
    /// `disk`: how busy the disk was since the last reading of the processes.
    pub(super) fn read(&mut self, now: &Now<'_>, part: &Part, disk: Option<f64>) -> Option<Doing> {
        let sweep = now.sweep()?;
        let of = |mine: Option<f64>, all: Option<f64>| {
            let (mine, all) = mine.zip(all)?;
            Some(if all > 0. { mine / all } else { 0. })
        };
        let amount = |work: Option<super::windows_parts::Work>| work.map(|work| work.amount);
        let doing = Doing {
            load: amount(part.load),
            io: of(amount(part.io), sweep.all.io),
            disk,
        };
        for (minute, value) in [
            (&mut self.cpu, amount(part.cpu)),
            (&mut self.load, doing.load),
            (&mut self.io, doing.io),
            (&mut self.moved, of(amount(part.disk), sweep.all.disk)),
            (&mut self.disk, disk),
        ] {
            minute.add(now.clock.now, Some(sweep.from), value);
        }
        let most = part.load.filter(|work| work.amount > 0.).or(part.io);
        self.likely = most.is_some_and(|work| work.likely);
        Some(doing)
    }

    pub(super) fn mean(&self, now: &Now<'_>) -> Doing {
        Doing {
            load: now.recent(&self.load),
            io: now.recent(&self.io),
            disk: now.recent(&self.disk),
        }
    }

    /// Chooses what the sentence names, the processor or the disk: the one that is worse.
    pub(super) fn say(&mut self, now: &Now<'_>, limits: &Work, span: &Span) -> Said {
        let doing = self.mean(now);
        let (cpu, io) = doing.terms(limits);
        let cpu_enters = doing.load.is_some_and(|load| load >= limits.cpu);
        let to_disk = io > cpu || (io == cpu && !cpu_enters && io_counts(&doing, limits));
        if span.begins() {
            self.by_disk = to_disk;
        } else if to_disk != self.by_disk {
            // When both are about the same, the sentence stays.
            let (mine, other) = if self.by_disk { (io, cpu) } else { (cpu, io) };
            if mine <= 0. || other >= mine + limits.other {
                self.by_disk = to_disk;
            }
        }
        let minute = if self.by_disk { &self.io } else { &self.cpu };
        Said {
            by_disk: self.by_disk,
            part: span.number(now, minute).unwrap_or(0.),
            worse: cpu.max(io),
        }
    }

    /// The whole processor, without the disk.
    pub(super) fn say_processor(&self, now: &Now<'_>, limits: &Work, span: &Span) -> Said {
        let (cpu, io) = self.mean(now).terms(limits);
        Said {
            by_disk: false,
            part: span.number(now, &self.cpu).unwrap_or(0.),
            worse: cpu.max(io),
        }
    }

    pub(super) fn evidence(
        &self,
        now: &Now<'_>,
        limits: &Work,
        span: &Span,
        condition: &Condition,
    ) -> Vec<Evidence> {
        let line = |signal, minute, limit| {
            let value = span.number(now, minute)?;
            Some(beyond(signal, share(value), share(limit), condition))
        };
        let lines = [
            line(SignalId::ProcCpu, &self.cpu, limits.cpu),
            line(SignalId::ProcIo, &self.io, limits.io),
        ];
        lines.into_iter().flatten().collect()
    }

    /// For the question whether it also explains what other rules found.
    pub(super) fn facts(&self, now: &Now<'_>) -> Facts {
        let doing = self.mean(now);
        let all = now.fresh_apps().and_then(|sweep| sweep.load);
        let part = doing.load.zip(all).filter(|(_, all)| *all > 0.);
        Facts {
            load_part: part.map(|(mine, all)| mine / all),
            io_part: doing.io,
            ..Facts::default()
        }
    }

    /// The apps by the same thing that the sentence names. What goes to the disks can be something
    /// else than what is read and written, because Windows keeps a lot in memory. If the two do
    /// not fit, the picture would show something else than the sentence.
    ///
    /// `part` is the lit one, with this name.
    pub(super) fn picture(
        &self,
        now: &Now<'_>,
        said: &Said,
        part: &Part,
        name: BarName,
    ) -> Picture {
        const CLOSE: f64 = 0.10;
        let lit = |value| {
            Some(Lit {
                groups: part.groups.into_iter().flatten().collect(),
                name: Some(name),
                value,
            })
        };
        if !said.by_disk {
            return below::apps_on_processor(now, None, lit(said.part));
        }
        let moved = now.recent(&self.moved);
        let moved = moved.filter(|moved| (moved - said.part).abs() <= CLOSE);
        let all = now.fresh_apps().and_then(|sweep| sweep.all.disk);
        match moved.zip(all) {
            Some((moved, all)) => below::apps_on_disk(now, lit(moved * all)),
            None => Picture::None,
        }
    }
}

fn io_counts(doing: &Doing, limits: &Work) -> bool {
    doing.io.is_some_and(|io| io >= limits.io) && doing.disk.is_some_and(|it| it >= limits.disk)
}

/// The list of the apps, sorted by what the sentence names.
pub(super) fn list(now: &Now<'_>, variant: VariantId) -> ActionId {
    let by_disk = matches!(
        variant,
        VariantId::UpdateInstallingDisk | VariantId::UpdateMaintenanceDisk | VariantId::AvScanDisk
    );
    processes(if by_disk {
        below::disk_is_counted(now).then_some(Column::Disk)
    } else {
        Some(Column::Cpu)
    })
}

/// The newest event that began something which no later event ended.
///
/// An end can be missing, for example because the PC was turned off. So one that is older than the
/// last start of Windows does not count, and none counts for longer than `hours`.
pub(super) fn open<'a>(
    now: &Now<'a>,
    signal: SignalId,
    begins: u16,
    ends: &[u16],
    hours: f64,
) -> Option<&'a SysEvent> {
    let longest = (hours * 3_600_000.) as u64;
    let start = now.frame.last_start.into_value().unwrap_or(Mono(0));
    let mut over = Vec::new();
    // From the newest one back, so that a second try of the same update counts again.
    for event in now.frame.events.iter().rev() {
        if event.signal != signal {
            continue;
        }
        if ends.contains(&event.event_id) {
            over.push(event.link);
        } else if event.event_id == begins
            && !over.contains(&event.link)
            && event.at >= start
            && now.clock.since(event.at) <= longest
        {
            return Some(event);
        }
    }
    None
}

/// The events and the services were not read yet. That is not the same as "there is nothing".
pub(super) fn is_waiting(now: &Now<'_>, events: SignalId) -> bool {
    let waits = |id| now.frame.signal(id) == Sig::Unavailable(Why::NotSampledYet);
    waits(events) || waits(SignalId::SvcPids)
}
