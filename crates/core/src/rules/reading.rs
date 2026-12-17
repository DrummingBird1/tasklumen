//! What the rules read in one frame: the values of the moment, and which of them are new.

use super::{
    Frame, Hold, Thresholds,
    condition::{Condition, Sample, Test},
    math::{Mean, seconds},
    sweep::{Sweep, Sweeps},
    track::{Clock, Minute},
    windows_parts::WindowsParts,
};
use crate::model::{
    DiskId, DiskRoles, DiskSample, FocusApp, GroupId, Media, Mono, Ratio, Sig, VolumeSample,
};

/// One frame, prepared for the rules.
pub(super) struct Now<'a> {
    pub(super) frame: &'a Frame<'a>,
    pub(super) limits: &'a Thresholds,
    pub(super) clock: Clock,
    pub(super) cpu: Processor,
    pub(super) mem: Memory,
    pub(super) disks: &'a [Disk],
    /// The part of the time in which a disk moved memory.
    pub(super) paging: Option<f64>,
    pub(super) apps: &'a Sweeps,
    pub(super) parts: &'a WindowsParts,
}

/// A part of the frame was read again. The time that the reading describes begins here.
///
/// Between two readings a value stays the same, and nothing may count it again.
pub(super) type New = Option<Mono>;

/// Shares are of the whole PC, unless it says something else.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Processor {
    pub(super) new: New,
    pub(super) total: Option<f64>,
    /// Without the work below normal priority. It gives way to everything else.
    pub(super) load: Option<f64>,
    pub(super) interrupts: Option<f64>,
    /// Of the logical processor that has the most of them.
    pub(super) interrupts_lp: Option<f64>,
}

/// Bytes, and page transfers per second.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Memory {
    pub(super) new: New,
    pub(super) installed: Option<f64>,
    pub(super) available: Option<f64>,
    /// What is promised to programs, and how much can be.
    pub(super) commit: Option<(f64, f64)>,
    pub(super) page_reads: Option<f64>,
    pub(super) pages: Option<f64>,
}

#[derive(Clone, Debug)]
pub(super) struct Disk {
    pub(super) id: DiskId,
    pub(super) new: New,
    pub(super) active: Option<f64>,
    /// Milliseconds.
    pub(super) latency: Option<f64>,
    /// Transfers per second.
    pub(super) reads: Option<f64>,
    pub(super) ops: Option<f64>,
    /// Bytes per second.
    pub(super) bytes: Option<f64>,
    /// From this latency on it is too slow.
    pub(super) limit: f64,
    pub(super) known_type: bool,
    pub(super) fixed: bool,
    pub(super) roles: Option<DiskRoles>,
    /// The first one in the alphabet.
    pub(super) letter: Option<char>,
    /// The means between the last two readings of the processes.
    pub(super) between: Between,
    seen: Seen,
    means: [Mean; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Between {
    pub(super) active: Option<f64>,
    pub(super) latency: Option<f64>,
    pub(super) bytes: Option<f64>,
}

impl Disk {
    /// The PC or the app in front needs it. If nobody knows, every built-in disk counts.
    pub(super) fn matters(&self) -> bool {
        self.roles.map_or(self.fixed, DiskRoles::any)
    }

    /// It has been asked for something and gives no answer.
    pub(super) fn is_stuck(&self) -> bool {
        self.ops == Some(0.) && self.latency.is_some_and(|latency| latency > 0.)
    }

    fn read(
        sample: &DiskSample,
        limits: &Thresholds,
        letter: Option<char>,
        old: Option<&Self>,
        clock: Clock,
    ) -> Self {
        let number = |value: &Sig<f32>| value.value().map(|value| f64::from(*value));
        let both = |one: Option<f64>, other: Option<f64>| Some(one? + other?);
        let reads = number(&sample.read_ops);
        let mut seen = old.map_or_else(Seen::default, |old| old.seen);
        let mut disk = Self {
            id: sample.id,
            new: seen.again(sample.at, clock),
            active: share(&sample.active),
            latency: number(&sample.latency),
            reads,
            ops: both(reads, number(&sample.write_ops)),
            bytes: both(number(&sample.read), number(&sample.write)),
            limit: limits.r03.latency(sample.media),
            known_type: sample.media != Media::Unknown,
            fixed: sample.fixed,
            roles: sample.roles.into_value(),
            letter,
            between: old.map_or_else(Between::default, |old| old.between),
            seen,
            means: old.map_or_else(Default::default, |old| old.means),
        };
        if let Some(from) = disk.new {
            let values = [disk.active, disk.latency, disk.bytes];
            for (mean, value) in disk.means.iter_mut().zip(values) {
                if let Some(value) = value {
                    mean.add(value, clock.since(from));
                }
            }
        }
        disk
    }

    /// The reading of all disks failed. The disk itself is still there.
    fn lose(&mut self, at: Mono, clock: Clock) {
        self.new = self.seen.again(at, clock);
        self.active = None;
        self.latency = None;
        self.reads = None;
        self.ops = None;
        self.bytes = None;
    }

    fn close_means(&mut self) {
        let [active, latency, bytes] = &mut self.means;
        self.between = Between {
            active: active.take(),
            latency: latency.take(),
            bytes: bytes.take(),
        };
    }
}

impl Now<'_> {
    /// The processes, if they were read for this frame.
    pub(super) fn sweep(&self) -> Option<&Sweep> {
        let newest = self.apps.newest();
        newest.filter(|sweep| sweep.at == self.clock.now)
    }

    /// The means of the last seconds, if the processes were read recently enough to say something
    /// about this moment.
    pub(super) fn fresh_apps(&self) -> Option<&Sweep> {
        let means = self.apps.means();
        means.filter(|sweep| sweep.is_fresh(self.clock.now))
    }

    /// For a test that only the list of the processes can answer.
    pub(super) fn of_sweep(&self, test: impl FnOnce(&Sweep) -> Option<Test>) -> Sample {
        match self.sweep() {
            Some(sweep) => Sample::rate(Some(sweep.from), test(sweep)),
            None if self.fresh_apps().is_some() => Sample::Nothing,
            None => Sample::Missing,
        }
    }

    /// The app that the user works with.
    pub(super) fn focus(&self) -> Option<FocusApp> {
        self.frame.windows.get()?.focus
    }

    /// The same, if it is in front or was until a moment ago.
    pub(super) fn in_front(&self) -> Option<GroupId> {
        const MOMENT_MS: u64 = 60_000;
        self.focus()
            .filter(|app| app.in_front || self.clock.since(app.last_front) < MOMENT_MS)
            .map(|app| app.group)
    }

    /// How much more a finding about this app matters.
    pub(super) fn relevance(&self, group: Option<GroupId>) -> f64 {
        let focus = self.focus().map(|app| app.group);
        if group.is_some() && group == focus {
            self.limits.rank.focus
        } else {
            1.
        }
    }

    /// If nobody knows which disk Windows is on, every built-in disk stands for it.
    pub(super) fn windows_disks(&self) -> impl Iterator<Item = &Disk> {
        with_role(self.disks, |roles| roles.windows)
    }

    pub(super) fn page_file_disks(&self) -> impl Iterator<Item = &Disk> {
        page_file_disks(self.disks)
    }

    /// The mean of the last seconds.
    pub(super) fn recent(&self, minute: &Minute) -> Option<f64> {
        minute.recent(self.clock.now, seconds(self.limits.rank.moment_s))
    }

    /// Gives a condition what this frame says: the new sample, and the same test on the means of
    /// the last seconds. Something that does not swing has no means, and its newest value counts.
    pub(super) fn tell(
        &self,
        condition: &mut Condition,
        hold: &Hold,
        sample: Sample,
        means: Option<Test>,
    ) {
        condition.observe(self.clock, hold, sample);
        condition.settle(self.clock, &self.limits.states, means);
    }
}

pub(super) fn highest(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.reduce(f64::max)
}

fn share(value: &Sig<Ratio>) -> Option<f64> {
    value.value().map(|share| f64::from(share.get()))
}

fn with_role(disks: &[Disk], role: fn(&DiskRoles) -> bool) -> impl Iterator<Item = &Disk> {
    let known = disks.iter().any(|disk| disk.roles.is_some());
    disks.iter().filter(move |disk| match &disk.roles {
        Some(roles) => role(roles),
        None => !known && disk.fixed,
    })
}

/// Without a page file it is the disk with Windows on it.
fn page_file_disks(disks: &[Disk]) -> impl Iterator<Item = &Disk> {
    let exists = with_role(disks, |roles| roles.pagefile).next().is_some();
    with_role(
        disks,
        if exists {
            |roles| roles.pagefile
        } else {
            |roles| roles.windows
        },
    )
}

/// Reads the frames one after the other.
#[derive(Clone, Debug, Default)]
pub(super) struct Reader {
    cpu: Seen,
    cpu_mean: Mean,
    mem: Seen,
    disks: Vec<Disk>,
    paging: Option<f64>,
    apps: Sweeps,
    parts: WindowsParts,
}

impl Reader {
    pub(super) fn read<'a>(
        &'a mut self,
        frame: &'a Frame<'a>,
        limits: &'a Thresholds,
        clock: Clock,
    ) -> Now<'a> {
        let cpu = self.read_processor(frame, clock);
        let mem = self.read_memory(frame, clock);
        self.read_disks(frame, limits, clock);
        self.read_paging(mem);
        self.read_apps(frame, limits, clock);
        Now {
            frame,
            limits,
            clock,
            cpu,
            mem,
            disks: &self.disks,
            paging: self.paging,
            apps: &self.apps,
            parts: &self.parts,
        }
    }

    fn read_processor(&mut self, frame: &Frame<'_>, clock: Clock) -> Processor {
        let new = self.cpu.again(frame.cpu.at, clock);
        let Some(cpu) = frame.cpu.get() else {
            return Processor {
                new,
                ..Processor::default()
            };
        };
        let total = share(&cpu.total);
        if let (Some(from), Some(total)) = (new, total) {
            self.cpu_mean.add(total, clock.since(from));
        }
        let low = share(&cpu.idle_prio.val).unwrap_or(0.);
        Processor {
            new,
            total,
            load: total.map(|total| (total - low).max(0.)),
            interrupts: share(&cpu.interrupts),
            interrupts_lp: share(&cpu.interrupts_lp),
        }
    }

    fn read_memory(&mut self, frame: &Frame<'_>, clock: Clock) -> Memory {
        let new = self.mem.again(frame.mem.at, clock);
        let Some(mem) = frame.mem.get().filter(|mem| mem.total > 0) else {
            return Memory {
                new,
                ..Memory::default()
            };
        };
        let bytes = |value: Sig<u64>| value.into_value().map(|value| value as f64);
        let rate = |value: Sig<f32>| value.into_value().map(f64::from);
        Memory {
            new,
            installed: Some(mem.total as f64),
            available: Some(mem.available as f64),
            commit: bytes(mem.commit)
                .zip(bytes(mem.commit_limit))
                .filter(|(_, limit)| *limit > 0.),
            page_reads: rate(mem.page_reads),
            pages: rate(mem.pages),
        }
    }

    fn read_disks(&mut self, frame: &Frame<'_>, limits: &Thresholds, clock: Clock) {
        let Some(samples) = frame.disks.get() else {
            for disk in &mut self.disks {
                disk.lose(frame.disks.at, clock);
            }
            return;
        };
        let letter = |id| {
            let on_it = |vol: &&VolumeSample| vol.disk == Some(id);
            let vols = frame.vols.get()?.iter().filter(on_it);
            vols.map(|vol| vol.letter).min()
        };
        let old = std::mem::take(&mut self.disks);
        self.disks = samples
            .iter()
            .map(|sample| {
                let before = old.iter().find(|disk| disk.id == sample.id);
                Disk::read(sample, limits, letter(sample.id), before, clock)
            })
            .collect();
    }

    /// While the disk is busy and finishes nothing, the pages that wait are not counted yet. So the
    /// last value stays.
    fn read_paging(&mut self, mem: Memory) {
        let slowest = page_file_disks(&self.disks)
            .filter_map(|disk| Some((disk.latency?, disk.is_stuck())))
            .reduce(|one, other| if other.0 > one.0 { other } else { one });
        self.paging = match mem.pages.zip(slowest) {
            Some((_, (_, true))) => self.paging,
            Some((pages, (latency, false))) => Some((pages * latency / 1000.).min(1.)),
            None => None,
        };
    }

    fn read_apps(&mut self, frame: &Frame<'_>, limits: &Thresholds, clock: Clock) {
        let Some(procs) = frame.procs else {
            return;
        };
        let before = self.apps.newest().map_or(clock.start, |apps| apps.at);
        let cpu = self.cpu_mean.take();
        self.disks.iter_mut().for_each(Disk::close_means);
        self.parts = WindowsParts::find(procs, frame.services.get());
        let bytes = self.disks.iter().filter_map(|disk| disk.between.bytes);
        let moved = bytes.reduce(|sum, one| sum + one);
        let sweep = Sweep::read(frame, procs, before, cpu, moved);
        let (moment, long) = (limits.rank.moment_s, limits.states.busy_s);
        self.apps.add(sweep, seconds(moment), seconds(long));
    }
}

/// Tells whether a part of the frame was read again.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Seen {
    /// When the part says that it was read, and the frame that brought it.
    at: Option<Mono>,
    frame: Option<Mono>,
}

impl Seen {
    pub(super) fn again(&mut self, at: Mono, clock: Clock) -> New {
        if self.at.replace(at) == Some(at) {
            return None;
        }
        Some(self.frame.replace(clock.now).unwrap_or(clock.start))
    }
}
