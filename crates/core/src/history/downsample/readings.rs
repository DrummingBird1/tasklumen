//! What the parts of a frame say, and for which time.
//!
//! The parts are read at different times and not equally often. A rate is the mean since the reading
//! before, so every reading stands for just that time, and not for the time until the next one.

use super::{columns::Column, sums::Value};
use crate::{
    model::{
        DiskRoles, DiskSample, GpuKind, MemSample, Mono, PowerMode, PowerSample, Ratio, Sig, Why,
    },
    rules::{Frame, Thresholds},
};
use smallvec::SmallVec;
use std::time::Duration;

/// A reading that comes later than this after the one before it says nothing about the time between.
pub(super) const LONGEST: Duration = Duration::from_mins(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) from: Mono,
    pub(super) to: Mono,
}

pub(super) struct Reading {
    pub(super) span: Span,
    pub(super) values: SmallVec<[Value; 8]>,
}

/// What a frame says that the one before did not say.
pub(super) struct News {
    /// There is no rate yet: the program or the PC has just started, or the PC slept.
    pub(super) starts: bool,
    pub(super) system: Vec<Reading>,
    pub(super) sweep: Sweep,
}

/// The times of the list of processes. The graphics cards and the network can have other sources
/// than the list.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Sweep {
    pub(super) list: Option<Span>,
    pub(super) gpu: Option<Span>,
    pub(super) net: Option<Span>,
}

/// The time of the last reading of one source.
#[derive(Clone, Copy, Debug, Default)]
struct Last(Option<Mono>);

impl Last {
    /// `None` for the first reading, and for one that was already there in the frame before.
    fn span(&mut self, at: Mono, since: Mono) -> Option<Span> {
        if self.0.is_some_and(|before| at <= before) {
            return None;
        }
        let from = self.0.replace(at)?.max(since);
        (at > from && at.since(from) <= LONGEST).then_some(Span { from, to: at })
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Readings {
    /// The PC woke up, or the history was turned on, at this time. No reading stands for the time
    /// before it.
    since: Option<Mono>,
    cpu: Last,
    low: Last,
    limit: Last,
    mem: Last,
    disks: Last,
    nics: Last,
    net: Last,
    gpus: Last,
    list: Last,
    app_gpu: Last,
    app_net: Last,
    paging: Option<f32>,
}

impl Readings {
    /// Nothing is known about the time until the next frame.
    pub(super) fn interrupt(&mut self) {
        *self = Self::default();
    }

    pub(super) fn read(&mut self, frame: &Frame<'_>) -> News {
        let starts = frame.cpu.read(|cpu| cpu.total).why() == Some(Why::NotSampledYet);
        let is_first = starts || self.since.is_none();
        if is_first {
            self.since = Some(frame.now);
        }
        let since = self.since.unwrap_or(frame.now);
        let system = self.system(frame, since);
        let sweep = self.sweep(frame, since);
        if is_first {
            // They only say where the next ones begin.
            return News {
                starts,
                system: Vec::new(),
                sweep: Sweep::default(),
            };
        }
        News {
            starts,
            system,
            sweep,
        }
    }

    fn sweep(&mut self, frame: &Frame<'_>, since: Mono) -> Sweep {
        let Some(procs) = frame.procs else {
            return Sweep::default();
        };
        let gpu = procs.gpu.as_ref();
        let net = procs.net.as_ref();
        Sweep {
            list: self.list.span(frame.apps.at.max(frame.now), since),
            gpu: gpu.and_then(|gpu| self.app_gpu.span(gpu.at, since)),
            net: net.and_then(|net| self.app_net.span(net.at, since)),
        }
    }

    fn system(&mut self, frame: &Frame<'_>, since: Mono) -> Vec<Reading> {
        let mut readings = Vec::new();
        let mut add = |last: &mut Last, at: Mono, values: SmallVec<[Value; 8]>| {
            if let Some(span) = last.span(at, since)
                && !values.is_empty()
            {
                readings.push(Reading { span, values });
            }
        };
        let share = |share: &Sig<Ratio>| share.value().map(|share| share.get());

        if let Some(cpu) = frame.cpu.get() {
            let mut values = Values::default();
            values.add(Column::Cpu, share(&cpu.total));
            values.add(Column::CpuMax, share(&cpu.total));
            values.add(Column::CpuDpc, share(&cpu.interrupts));
            // It stands until something changes, so it has no reading of its own.
            values.add(Column::Power, frame.power.get().and_then(power_bits));
            add(&mut self.cpu, frame.cpu.at, values.0);

            let mut values = Values::default();
            values.add(Column::CpuLow, share(&cpu.idle_prio.val));
            add(&mut self.low, cpu.idle_prio.at, values.0);
        }

        // Both say how fast the processor may run. The lower one counts.
        let limits = [
            frame.cpu.get().map(|cpu| (cpu.limit.at, cpu.limit.val)),
            frame
                .thermal
                .get()
                .map(|heat| (frame.thermal.at, heat.limit)),
        ];
        if let Some(at) = limits.iter().flatten().map(|(at, _)| *at).max() {
            let lowest = limits
                .iter()
                .flatten()
                .filter_map(|(_, limit)| share(limit));
            let mut values = Values::default();
            values.add(Column::CpuLimit, lowest.reduce(f32::min));
            add(&mut self.limit, at, values.0);
        }

        let disks = frame.disks.get().map_or(&[][..], Vec::as_slice);
        if let Some(mem) = frame.mem.get() {
            self.paging = paging(mem, disks, self.paging);
            let bytes = |size: &Sig<u64>| size.value().map(|size| *size as f32);
            let mut values = Values::default();
            values.add(Column::MemAvail, Some(mem.available as f32));
            values.add(Column::Commit, bytes(&mem.commit));
            values.add(Column::CommitLimit, bytes(&mem.commit_limit));
            values.add(Column::Paging, self.paging);
            values.add(Column::PagingMax, self.paging);
            add(&mut self.mem, frame.mem.at, values.0);
        }

        // The disks are read one by one. The newest of them says how old this reading is.
        let at = disks
            .iter()
            .map(|disk| disk.at)
            .fold(frame.disks.at, Mono::max);
        add(&mut self.disks, at, disk_values(disks));

        if let Some(nics) = frame.nics.get() {
            let mut values = Values::default();
            values.add(Column::NetReceive, sum(nics.iter().map(|nic| nic.rx)));
            values.add(Column::NetSend, sum(nics.iter().map(|nic| nic.tx)));
            add(&mut self.nics, frame.nics.at, values.0);
        }

        if let Some(tcp) = frame.net.get().and_then(|net| net.tcp.value()) {
            // Windows does not count a segment that is sent again among the sent ones.
            let segments = tcp.sent + tcp.resent;
            let resent = Ratio::of(tcp.resent.into(), segments.into());
            let mut values = Values::default();
            values.weighted(Column::Resent, share(&resent).unwrap_or(0.), segments);
            add(&mut self.net, frame.net.at, values.0);
        }

        if let Some(gpus) = frame.gpus.get() {
            let gpus = || gpus.iter().filter(|gpu| gpu.kind == GpuKind::Gpu);
            let busiest = gpus().filter_map(|gpu| share(&gpu.load)).reduce(f32::max);
            let memory = gpus().map(|gpu| gpu.dedicated.map(|size| size as f32));
            let mut values = Values::default();
            values.add(Column::Gpu, busiest);
            values.add(Column::GpuMax, busiest);
            values.add(Column::GpuMemory, sum(memory));
            add(&mut self.gpus, frame.gpus.at, values.0);
        }
        readings
    }
}

#[derive(Default)]
struct Values(SmallVec<[Value; 8]>);

impl Values {
    fn add(&mut self, column: Column, value: Option<f32>) {
        if let Some(value) = value {
            self.weighted(column, value, 1.);
        }
    }

    fn weighted(&mut self, column: Column, value: f32, weight: f32) {
        self.0.push(Value {
            column,
            value,
            weight,
        });
    }
}

/// Of the devices that have a value. `None` if there is none.
fn sum(values: impl Iterator<Item = Sig<f32>>) -> Option<f32> {
    values
        .filter_map(Sig::into_value)
        .reduce(|one, other| one + other)
}

/// Transfers per second.
fn transfers(disk: &DiskSample) -> Option<f32> {
    Some(disk.read_ops.value()? + disk.write_ops.value()?)
}

fn disk_values(disks: &[DiskSample]) -> SmallVec<[Value; 8]> {
    let mut values = Values::default();
    let mut busiest: Option<(f32, &DiskSample)> = None;
    for disk in disks {
        if let Some(active) = disk.active.value()
            && busiest.is_none_or(|(most, _)| active.get() > most)
        {
            busiest = Some((active.get(), disk));
        }
    }
    if let Some((active, disk)) = busiest {
        values.add(Column::DiskBusy, Some(active));
        values.add(Column::DiskBusyMax, Some(active));
        let ops = transfers(disk);
        values.add(Column::DiskOps, ops);
        if let Some(latency) = disk.latency.value() {
            if let Some(ops) = ops {
                values.weighted(Column::DiskLatency, *latency, ops);
            }
            // While nothing completes it rises, and it is 0 only for a disk without work.
            let waits = if *latency > 0. { 1. } else { 0. };
            values.weighted(Column::DiskLatencyMax, *latency, waits);
        }
    }
    // For every reading, because the means of a minute do not say it: a disk that hangs has no latency
    // there.
    let strain = Thresholds::default().disk_strain(disks);
    values.add(Column::DiskStrain, strain);
    values.add(Column::DiskRead, sum(disks.iter().map(|disk| disk.read)));
    values.add(Column::DiskWrite, sum(disks.iter().map(|disk| disk.write)));
    values.0
}

/// The share of the time in which the disk with the page file moved memory, calculated like in the
/// rules. `before` is the result of the last reading.
fn paging(mem: &MemSample, disks: &[DiskSample], before: Option<f32>) -> Option<f32> {
    let pages = *mem.pages.value()?;
    let with_file = with_role(disks, |roles| roles.pagefile);
    let chosen = if with_file.is_empty() {
        with_role(disks, |roles| roles.windows)
    } else {
        with_file
    };
    let latencies = chosen
        .into_iter()
        .filter_map(|disk| Some((disk.latency.into_value()?, disk)));
    let (latency, disk) = latencies.max_by(|(one, _), (other, _)| one.total_cmp(other))?;
    if latency > 0. && transfers(disk) == Some(0.) {
        // The disk completes nothing, and the pages that wait are counted only when they are through.
        return before;
    }
    Some((pages * latency / 1000.).min(1.))
}

/// If nobody knows what the disks are for, every built-in one counts.
fn with_role(disks: &[DiskSample], role: fn(&DiskRoles) -> bool) -> Vec<&DiskSample> {
    let known = disks.iter().any(|disk| disk.roles.value().is_some());
    let chosen = disks.iter().filter(|disk| match disk.roles.value() {
        Some(roles) => role(roles),
        None => !known && disk.fixed,
    });
    chosen.collect()
}

/// See [`Column::Power`].
fn power_bits(power: &PowerSample) -> Option<f32> {
    let mode = power.mode.value().copied();
    let source = power.source.value();
    if mode.is_none() && source.is_none() {
        return None;
    }
    let battery = u8::from(source.is_some_and(|source| !source.on_ac));
    let saver = u8::from(mode == Some(PowerMode::Saver)) << 1;
    let mode = mode.map_or(0, |mode| mode as u8 + 1) << 2;
    Some((battery | saver | mode).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskId, Media, PowerSource, Timed};

    fn disk(active: f32, latency: f32, ops: f32, roles: Option<DiskRoles>) -> DiskSample {
        let at = Mono(0);
        DiskSample {
            id: DiskId {
                number: 0,
                generation: 0,
            },
            at,
            media: Media::Ssd,
            fixed: true,
            roles: Sig::from_option(roles, Why::NotSampledYet),
            active: Ratio::of(active.into(), 1.),
            latency: Sig::Value(latency),
            read: Sig::Value(0.),
            write: Sig::Value(0.),
            read_ops: Sig::Value(ops),
            write_ops: Sig::Value(0.),
            queue: Sig::Value(0),
            temp: Timed::missing(at, Why::NotSupported),
        }
    }

    fn mem(pages: f32) -> MemSample {
        let missing = Sig::Unavailable(Why::SourceFailed);
        MemSample {
            total: 1,
            available: 1,
            commit: missing,
            commit_limit: missing,
            page_reads: Sig::Value(pages),
            pages: Sig::Value(pages),
            composition: Timed::missing(Mono(0), Why::Paused),
            compressed: Timed::missing(Mono(0), Why::Paused),
            paged_pool: missing,
            nonpaged_pool: missing,
        }
    }

    const PAGEFILE: Option<DiskRoles> = Some(DiskRoles {
        windows: false,
        pagefile: true,
        focus: false,
    });
    const WINDOWS: Option<DiskRoles> = Some(DiskRoles {
        windows: true,
        pagefile: false,
        focus: false,
    });

    #[test]
    fn a_reading_stands_for_the_time_since_the_one_before() {
        let mut last = Last::default();
        let since = Mono(100);
        assert_eq!(last.span(Mono(100), since), None);
        assert_eq!(last.span(Mono(100), since), None);
        let span = |from, to| {
            Some(Span {
                from: Mono(from),
                to: Mono(to),
            })
        };
        assert_eq!(last.span(Mono(1100), since), span(100, 1100));
        // The PC slept until 5000.
        assert_eq!(last.span(Mono(6000), Mono(5000)), span(5000, 6000));
        // Late is still a reading, but not after such a long time.
        let late = Mono(6000).plus(LONGEST);
        assert_eq!(last.span(late, since), span(6000, late.0));
        assert_eq!(last.span(Mono(late.0 * 3), since), None);
    }

    #[test]
    fn paging_looks_at_the_disk_with_the_page_file() {
        let value = |disks: &[DiskSample], before| paging(&mem(50.), disks, before);
        let file = disk(0.5, 4., 10., PAGEFILE);
        let system = disk(0.5, 8., 10., WINDOWS);
        let unknown = disk(0.5, 2., 10., None);
        assert_eq!(value(&[system.clone(), file.clone()], None), Some(0.2));
        assert_eq!(value(&[unknown.clone(), system], None), Some(0.4));
        assert_eq!(value(&[unknown, disk(0.5, 1., 1., None)], None), Some(0.1));
        assert_eq!(value(&[], None), None);
        // It is busy and completes nothing.
        let hangs = disk(1., 900., 0., PAGEFILE);
        assert_eq!(value(std::slice::from_ref(&hangs), Some(0.3)), Some(0.3));
        assert_eq!(value(&[hangs], None), None);
        // It has nothing to do.
        assert_eq!(value(&[disk(0., 0., 0., PAGEFILE)], Some(0.3)), Some(0.));
        let mut blind = file;
        blind.latency = Sig::Unavailable(Why::SourceFailed);
        assert_eq!(value(&[blind], Some(0.3)), None);
    }

    #[test]
    fn the_strain_is_that_of_the_worst_disk_that_is_needed() {
        let strain = |disks: &[DiskSample]| {
            let strain = Thresholds::default().disk_strain(disks)?;
            Some((strain * 1000.).round() / 1000.)
        };
        let file = disk(0.9, 10., 400., PAGEFILE);
        assert_eq!(strain(std::slice::from_ref(&file)), Some(1.));
        let mut hard = file.clone();
        hard.media = Media::Hdd;
        assert_eq!(strain(std::slice::from_ref(&hard)), Some(0.4));
        // A stick that nobody needs can be as slow as it wants.
        let none = Some(DiskRoles {
            windows: false,
            pagefile: false,
            focus: false,
        });
        assert_eq!(strain(&[disk(1., 900., 1., none), hard]), Some(0.4));
        assert_eq!(strain(&[disk(1., 900., 1., none)]), None);
        // It is asked for little and takes long. With much data that would be normal.
        let mut slow = disk(0.5, 90., 5., WINDOWS);
        assert_eq!(strain(std::slice::from_ref(&slow)), Some(0.9));
        slow.read = Sig::Value(2e7);
        assert_eq!(strain(std::slice::from_ref(&slow)), Some(0.556));
        // It hangs.
        assert_eq!(strain(&[disk(1., 5000., 0., WINDOWS)]), Some(1.25));
        assert_eq!(strain(&[disk(0., 0., 0., WINDOWS)]), Some(0.));
        slow.latency = Sig::Unavailable(Why::SourceFailed);
        assert_eq!(strain(&[slow]), None);
    }

    #[test]
    fn the_latency_is_that_of_the_busiest_disk() {
        let values = disk_values(&[
            disk(0.1, 80., 5., None),
            disk(0.9, 2., 400., None),
            disk(0.9, 3., 500., None),
        ]);
        let of = |column: Column| {
            let value = values.iter().find(|value| value.column == column).unwrap();
            (value.value, value.weight)
        };
        assert_eq!(of(Column::DiskBusy), (0.9, 1.));
        assert_eq!(of(Column::DiskLatency), (2., 400.));
        assert_eq!(of(Column::DiskOps), (400., 1.));
    }

    #[test]
    fn the_power_state_has_its_bits() {
        let power = |mode, on_ac| PowerSample {
            mode,
            source: Sig::Value(PowerSource {
                on_ac,
                battery: None,
            }),
        };
        let unknown = Sig::Unavailable(Why::NotSampledYet);
        assert_eq!(power_bits(&power(unknown, true)), Some(0.));
        let saver = power(Sig::Value(PowerMode::Saver), false);
        assert_eq!(power_bits(&saver), Some(7.));
        let balanced = power(Sig::Value(PowerMode::Balanced), true);
        assert_eq!(power_bits(&balanced), Some(12.));
        let nothing = PowerSample {
            mode: unknown,
            source: Sig::Unavailable(Why::SourceFailed),
        };
        assert_eq!(power_bits(&nothing), None);
    }
}
