//! What the limits mean for a chart, so that no page has a limit of its own that says something
//! else than the rules.

use super::Thresholds;
use crate::{
    history::{Bucket, Metric},
    model::{DiskSample, NicId, PerfView, Sig, SignalId, Snapshot},
    rules::{Arg, math::ratio},
};

impl Thresholds {
    /// From here on a rule counts this reading. `None`: no rule has a limit for it, or what the
    /// limit depends on is not known.
    pub fn line(&self, view: PerfView, signal: SignalId, now: &Snapshot) -> Option<Arg> {
        match (view, signal) {
            (PerfView::Cpu, SignalId::CpuTotal) => Some(Arg::Share(ratio(self.r02.load))),
            (PerfView::Memory, SignalId::MemAvailable) => {
                let installed = now.mem.get()?.total as f64;
                Some(Arg::Bytes(self.r01.line(installed) as u64))
            }
            (PerfView::Disk(_), SignalId::DiskActive) => Some(Arg::Share(ratio(self.r03.active))),
            (PerfView::Disk(id), SignalId::DiskLatency) => {
                let disk = now.disks.get()?.iter().find(|disk| disk.id == id)?;
                Some(Arg::Latency(self.r03.latency(disk.media) as f32))
            }
            (PerfView::Nic(id), SignalId::NicRx | SignalId::NicTx) => {
                let link = default_link(now, id)?;
                let bits = if signal == SignalId::NicRx {
                    link.rx
                } else {
                    link.tx
                };
                Some(Arg::Bits((self.r11.link * bits as f64) as f32))
            }
            (PerfView::Gpu(_), SignalId::GpuLoad) => Some(Arg::Share(ratio(self.r08.load))),
            (PerfView::Gpu(id), SignalId::GpuDedicated) => {
                let gpus = now.gpus.get()?;
                let gpu = gpus.iter().find(|gpu| gpu.id == id)?;
                let total = *gpu.dedicated_total.value()? as f64;
                let counts = total >= self.r08.memory_least_gb * super::GB;
                counts.then_some(Arg::Bytes((self.r08.memory * total) as u64))
            }
            _ => None,
        }
    }

    /// How close the PC came in this minute to what a rule would report. 1 is the limit, and more
    /// is possible. `None`: too little was measured.
    ///
    /// `found`: stored findings of R01 to R04 cover more than half of the minute. Then it is at
    /// least 1.
    ///
    /// `now` says how much memory there is.
    pub fn strain(&self, minute: &Bucket, now: &Snapshot, found: bool) -> Option<f32> {
        let get = |metric| minute.get(metric).map(f64::from);

        let cpu = get(Metric::Cpu);
        let processor = cpu.map(|cpu| {
            let load = cpu - get(Metric::CpuLow).unwrap_or(0.);
            load / self.r02.load
        });

        let disk = get(Metric::DiskStrain);

        let installed = now.mem.get().map(|mem| mem.total as f64);
        let memory = get(Metric::MemAvailable)
            .zip(installed)
            .map(|(available, installed)| {
                let available = available.max(1.);
                let empty = self.r01.empty(installed) / available;
                let low = get(Metric::Paging).map(|paging| {
                    (self.r01.low(installed) / available).min(paging / self.r01.paging)
                });
                low.map_or(empty, |low| low.max(empty))
            });

        let slowed = get(Metric::CpuLimit)
            .zip(cpu)
            .map(|(limit, cpu)| ((1. - limit) / (1. - self.r04.limit)).min(cpu / self.r04.cpu));

        [processor, disk, memory, slowed]
            .into_iter()
            .flatten()
            .reduce(f64::max)
            .map(|strain| strain.max(if found { 1. } else { 0. }) as f32)
    }

    /// The part of the disks in [`Self::strain`], from one sample: of the disk for which it is the
    /// largest, with the limit of that disk. At most 1.25. The history keeps the mean
    /// of it.
    ///
    /// `None`: no disk has a reading.
    pub fn disk_strain(&self, disks: &[DiskSample]) -> Option<f32> {
        let disks = disks.iter().filter(|disk| matters(disk));
        disks
            .filter_map(|disk| self.strain_of(disk))
            .reduce(f64::max)
            .map(|strain| strain.min(DISK_STRAIN_MAX) as f32)
    }

    fn strain_of(&self, disk: &DiskSample) -> Option<f64> {
        let active = f64::from(disk.active.value()?.get());
        let latency = f64::from(*disk.latency.value()?);
        let busy = (active / self.r03.active).min(latency / self.r03.latency(disk.media));
        let slow = (active / self.r03.slow_active).min(latency / self.r03.slow_ms);
        Some(if self.does_little(disk) {
            busy.max(slow)
        } else {
            busy
        })
    }

    /// A long time for each request says something only if the disk does not move much meanwhile.
    fn does_little(&self, disk: &DiskSample) -> bool {
        let sum =
            |a: &Sig<f32>, b: &Sig<f32>| Some(f64::from(*a.value()?) + f64::from(*b.value()?));
        let few = sum(&disk.read_ops, &disk.write_ops).is_some_and(|ops| ops <= self.r03.slow_ops);
        let small =
            sum(&disk.read, &disk.write).is_some_and(|bytes| bytes < self.r03.slow_mb * super::MB);
        few && small
    }
}

/// So that one second of a disk that hangs does not fill a whole minute.
const DISK_STRAIN_MAX: f64 = 1.25;

/// Whether the whole PC waits for this disk. As long as nobody knows, a fixed disk counts.
fn matters(disk: &DiskSample) -> bool {
    disk.roles.value().map_or(disk.fixed, |roles| roles.any())
}

/// Only the adapter that carries the traffic of the PC has a limit.
fn default_link(now: &Snapshot, id: NicId) -> Option<crate::model::LinkSpeed> {
    let default = now.net.get()?.default_if.into_value()??;
    let nic = now.nics.get()?.iter().find(|nic| nic.id == id)?;
    (default == id).then_some(())?;
    nic.link.into_value()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskId, DiskRoles, Media, MemSample, Mono, Sec, Timed, Why};

    const GB: u64 = 1 << 30;

    fn pc(media: Media) -> Snapshot {
        let at = Mono(1000);
        let why = Why::NotSampledYet;
        let mut now = Snapshot::empty(1, at, 0, why);
        now.mem = Sec::new(
            at,
            MemSample {
                total: 8 * GB,
                available: 4 * GB,
                commit: Sig::Unavailable(why),
                commit_limit: Sig::Unavailable(why),
                page_reads: Sig::Unavailable(why),
                pages: Sig::Unavailable(why),
                composition: Timed::missing(at, why),
                compressed: Timed::missing(at, why),
                paged_pool: Sig::Unavailable(why),
                nonpaged_pool: Sig::Unavailable(why),
            },
        );
        let disk = DiskSample {
            id: DISK,
            at,
            media,
            fixed: true,
            roles: Sig::Value(DiskRoles {
                windows: true,
                ..DiskRoles::default()
            }),
            active: Sig::Unavailable(why),
            latency: Sig::Unavailable(why),
            read: Sig::Unavailable(why),
            write: Sig::Unavailable(why),
            read_ops: Sig::Unavailable(why),
            write_ops: Sig::Unavailable(why),
            queue: Sig::Unavailable(why),
            temp: Timed::missing(at, why),
        };
        now.disks = Sec::new(at, vec![disk]);
        now
    }

    const DISK: DiskId = DiskId {
        number: 0,
        generation: 0,
    };

    fn minute(values: &[(Metric, f32)]) -> Bucket {
        Bucket {
            t: 0,
            cov_s: 60,
            values: values.to_vec(),
        }
    }

    #[test]
    fn strain_is_one_exactly_at_the_limit_of_a_rule() {
        let limits = Thresholds::default();
        let low = limits.r01.low(8. * GB as f64) as f32;
        for (values, expected) in [
            (&[(Metric::Cpu, 0.85)][..], Some(1.)),
            (&[(Metric::Cpu, 0.95), (Metric::CpuLow, 0.95)], Some(0.)),
            (&[(Metric::DiskStrain, 1.1), (Metric::Cpu, 0.1)], Some(1.1)),
            (&[(Metric::DiskBusy, 1.), (Metric::DiskLatency, 90.)], None),
            (
                &[(Metric::MemAvailable, low), (Metric::Paging, 0.5)],
                Some(1.),
            ),
            (
                &[(Metric::MemAvailable, low), (Metric::Paging, 0.)],
                Some(0.61),
            ),
            (&[(Metric::CpuLimit, 0.6), (Metric::Cpu, 0.5)], Some(1.)),
            (&[(Metric::CpuLimit, 0.6), (Metric::Cpu, 0.05)], Some(0.1)),
            (&[], None),
        ] {
            let strain = limits.strain(&minute(values), &pc(Media::Ssd), false);
            let same = match (strain, expected) {
                (Some(strain), Some(expected)) => (strain - expected).abs() < 0.01,
                (strain, expected) => strain == expected,
            };
            assert!(same, "{values:?}: {strain:?} instead of {expected:?}");
        }
    }

    #[test]
    fn a_minute_with_a_finding_reaches_the_line() {
        let limits = Thresholds::default();
        let now = pc(Media::Ssd);
        let strain = |values, found| limits.strain(&minute(values), &now, found);
        assert_eq!(strain(&[(Metric::Cpu, 0.)], true), Some(1.));
        assert_eq!(strain(&[(Metric::DiskStrain, 1.2)], true), Some(1.2));
        // It stays a gap if nothing was measured.
        assert_eq!(strain(&[], true), None);
    }

    /// Transfers per second, and MB per second.
    fn disk(media: Media, active: f64, latency: f32, ops: f32, mb: f32) -> DiskSample {
        let mut disk = pc(media).disks.get().unwrap()[0].clone();
        disk.active = Sig::Value(ratio(active));
        disk.latency = Sig::Value(latency);
        disk.read_ops = Sig::Value(ops);
        disk.write_ops = Sig::Value(0.);
        disk.read = Sig::Value(mb * 1_048_576.);
        disk.write = Sig::Value(0.);
        disk
    }

    fn disk_strain(disks: Vec<DiskSample>) -> Option<f32> {
        Thresholds::default().disk_strain(&disks)
    }

    #[test]
    fn the_strain_of_a_disk_is_one_at_the_limits_of_its_rule() {
        use Media::{Hdd, Ssd};
        for (disk, expected) in [
            (disk(Ssd, 0.9, 10., 900., 90.), 1.),
            (disk(Hdd, 0.9, 25., 90., 90.), 1.),
            // Busy, but fast.
            (disk(Ssd, 1., 1., 9000., 900.), 0.1),
            (disk(Ssd, 0., 0., 0., 0.), 0.),
            // Slow with little to do.
            (disk(Hdd, 0.5, 100., 20., 5.), 1.),
            // The same times, but it copies large files or has many transfers.
            (disk(Hdd, 0.45, 200., 40., 40.), 0.5),
            (disk(Hdd, 0.45, 200., 60., 5.), 0.5),
            // It hangs.
            (disk(Ssd, 1., 30_000., 0., 0.), 1.25),
        ] {
            let strain = disk_strain(vec![disk.clone()]).unwrap();
            assert!((strain - expected).abs() < 0.001, "{disk:?}: {strain}");
        }
    }

    #[test]
    fn only_disks_that_the_pc_waits_for_count_and_the_worst_one_wins() {
        let hangs = || disk(Media::Ssd, 1., 30_000., 0., 0.);
        let calm = || disk(Media::Ssd, 0.09, 10., 10., 1.);
        let strain = |disks| disk_strain(disks).map(|strain| (strain * 100.).round());

        let mut other = hangs();
        other.roles = Sig::Value(DiskRoles::default());
        assert_eq!(strain(vec![calm(), other.clone()]), Some(10.));
        assert_eq!(strain(vec![calm(), hangs()]), Some(125.));

        other.roles = Sig::Unavailable(Why::NotSampledYet);
        assert_eq!(strain(vec![calm(), other.clone()]), Some(125.));
        other.fixed = false;
        assert_eq!(strain(vec![other.clone()]), None);

        // Without a reading there is nothing to say, and it does not hide the others.
        let mut silent = hangs();
        silent.active = Sig::Unavailable(Why::SourceFailed);
        assert_eq!(strain(vec![silent.clone()]), None);
        assert_eq!(strain(vec![silent, calm()]), Some(10.));
        assert_eq!(strain(Vec::new()), None);
    }

    #[test]
    fn a_line_belongs_to_the_device() {
        let limits = Thresholds::default();
        let latency = |media| limits.line(PerfView::Disk(DISK), SignalId::DiskLatency, &pc(media));
        assert_eq!(latency(Media::Ssd), Some(Arg::Latency(10.)));
        assert_eq!(latency(Media::Unknown), Some(Arg::Latency(25.)));
        let now = pc(Media::Hdd);
        let memory = limits.line(PerfView::Memory, SignalId::MemAvailable, &now);
        assert_eq!(memory, Some(Arg::Bytes(8 * GB / 10)));
        let other = PerfView::Disk(DiskId {
            number: 1,
            generation: 0,
        });
        assert_eq!(limits.line(other, SignalId::DiskLatency, &now), None);
        assert_eq!(
            limits.line(PerfView::Cpu, SignalId::CpuInterrupts, &now),
            None
        );
        let nic = PerfView::Nic(NicId(1));
        assert_eq!(limits.line(nic, SignalId::NicRx, &now), None);
    }
}
