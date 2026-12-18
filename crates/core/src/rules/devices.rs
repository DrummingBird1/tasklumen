//! How each device is doing, in the same words as the main sentence.

use super::{
    Arg, ArgName, Args, Device, HeadId, Standing,
    below::Lines,
    calm::{Calm, Resource, Side},
    candidate::{bits, bytes, latency, share},
    math::seconds,
    reading::{Disk, New, Now, Seen},
    thresholds::GB,
    track::Minute,
};
use crate::model::{GpuKind, GpuSample, Mono, NicSample, PerfView, Sig};

/// What is known about each device that had a reading in the last frame.
#[derive(Clone, Debug, Default)]
pub(super) struct Devices {
    known: Vec<Known>,
    nics: Seen,
    gpus: Seen,
}

#[derive(Clone, Debug)]
struct Known {
    view: PerfView,
    /// The first reading.
    first: Mono,
    /// Since when it has been normal in every frame. `None`: it is not normal now.
    normal: Option<Mono>,
    /// The last minute of [`Look::values`].
    minutes: [Minute; 3],
    /// The last time that a request to this disk took.
    latency: Option<f64>,
    lines: Lines<Option<Standing>, HeadId>,
}

/// What the rules say about a device now.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Report {
    /// A rule reports it.
    pub(super) is_over: bool,
    pub(super) cause: Option<Cause>,
}

/// What the first line can say more about it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Cause {
    /// The processor may only have this share of its normal speed.
    Slowed(f64),
    /// For so many seconds the disk has been busy without finishing a request. No rule has to report
    /// that.
    Silent(u32),
    /// Bits per second.
    NetworkFull {
        speed: f64,
        link: f64,
    },
    /// The share that had to be sent again.
    NetworkLoss(f64),
    GraphicsMemory,
}

/// One device in this frame.
#[derive(Clone, Copy, Debug)]
struct Look {
    view: PerfView,
    new: New,
    /// Also that no line in its charts is crossed. `None`: no rule judges this device.
    is_normal: Option<bool>,
    /// - the processor: all its work, and the same without work below normal priority
    /// - the memory: what is free, and what is promised to programs
    /// - a disk: how busy it is, the time of a request, and transfers per second
    /// - a network adapter: bits per second that it receives and that it sends
    /// - a graphics card: how busy it is, and what is used of its memory
    values: [Option<f64>; 3],
    /// - the memory: how much there is, and how much can be promised
    /// - a disk: the time of a request from which it is too slow
    /// - a graphics card: how much memory it has
    wholes: [Option<f64>; 2],
}

impl Devices {
    /// `report`: what the rules say about a device.
    ///
    /// A device without a reading is left out.
    pub(super) fn read(
        &mut self,
        now: &Now<'_>,
        calm: &Calm,
        report: impl Fn(PerfView) -> Report,
    ) -> Vec<Device> {
        let clock = now.clock;
        let nics = self.nics.again(now.frame.nics.at, clock);
        let gpus = self.gpus.again(now.frame.gpus.at, clock);
        let mut before = std::mem::take(&mut self.known);
        let mut devices = Vec::new();
        for look in looks(now, calm, nics, gpus) {
            let place = before.iter().position(|one| one.view == look.view);
            let mut known = match place {
                Some(place) => before.swap_remove(place),
                None => Known::new(look.view, clock.now),
            };
            known.read(now, &look);
            let report = report(look.view);
            let standing = known.standing(now, &look, report);
            let head = known.head(now, &look, standing, report);
            devices.extend(head.map(|(head, args)| Device {
                view: look.view,
                standing,
                head,
                args,
            }));
            self.known.push(known);
        }
        devices
    }
}

impl Known {
    fn new(view: PerfView, first: Mono) -> Self {
        Self {
            view,
            first,
            // Until the first frame is read.
            normal: Some(first),
            minutes: Default::default(),
            latency: None,
            lines: Lines::default(),
        }
    }

    fn read(&mut self, now: &Now<'_>, look: &Look) {
        for (minute, value) in self.minutes.iter_mut().zip(look.values) {
            minute.add(now.clock.now, look.new, value);
        }
        self.normal = (look.is_normal == Some(true)).then(|| self.normal.unwrap_or(now.clock.now));
        if let (PerfView::Disk(_), [_, waits, _]) = (look.view, &self.minutes) {
            let waits = now.recent(waits).filter(|waits| *waits > 0.);
            self.latency = waits.or(self.latency);
        }
    }

    /// One that was not followed for long enough to say how it is has none yet.
    fn standing(&self, now: &Now<'_>, look: &Look, report: Report) -> Option<Standing> {
        let moment = seconds(now.limits.states.calm_s);
        let is_normal = |since: Mono| now.clock.since(since) >= moment;
        if report.is_over {
            Some(Standing::Over)
        } else if look.is_normal.is_none() {
            None
        } else if self.normal.is_some_and(is_normal) {
            Some(Standing::Normal)
        } else if self.normal == Some(self.first) {
            None
        } else {
            Some(Standing::Busy)
        }
    }

    /// The first line on its page. The numbers are the means of the last seconds.
    fn head(
        &mut self,
        now: &Now<'_>,
        look: &Look,
        standing: Option<Standing>,
        report: Report,
    ) -> Option<(HeadId, Args)> {
        let limits = now.limits;
        let [one, other, _] = &self.minutes;
        let [first, second, _] = look.values;
        let mean = |minute: &Minute| now.recent(minute).or_else(|| minute.last());
        let first = mean(one).or(first)?;
        let second = mean(other).or(second);
        let is_over = standing == Some(Standing::Over);
        let is_normal = standing == Some(Standing::Normal);
        let cause = report.cause;
        let lines = &mut self.lines;
        let pct = (ArgName::Pct, share(first));
        let only = |arg: (ArgName, Arg)| Args::from([arg]);
        match look.view {
            PerfView::Cpu => {
                let slowed = match cause {
                    Some(Cause::Slowed(limit)) if is_over && limit <= limits.r04.limit_exit => {
                        Some(limit)
                    }
                    _ => None,
                };
                let busy = limits.calm.load;
                let gives_way = first >= busy && second.is_some_and(|load| load < busy);
                let rows = [
                    (HeadId::ProcessorSlowed, slowed.is_some()),
                    (HeadId::ProcessorLow, gives_way),
                    (HeadId::ProcessorNormal, is_normal),
                ];
                let head = lines.choose(now, standing, &rows, HeadId::Processor);
                let args = match slowed {
                    Some(limit) if head == HeadId::ProcessorSlowed => {
                        Args::from([pct, (ArgName::Limit, share(limit))])
                    }
                    _ => only(pct),
                };
                Some((head, args))
            }
            PerfView::Memory => {
                let [installed, can_be] = look.wholes;
                let installed = installed?;
                let taken = second.zip(can_be);
                let taken = taken.filter(|(it, all)| *it >= limits.r01.commit_exit * all);
                let rows = [
                    (
                        HeadId::MemoryLow,
                        is_over && first < limits.r01.line(installed),
                    ),
                    (HeadId::MemoryCommit, is_over && taken.is_some()),
                    (HeadId::MemoryNormal, is_normal),
                ];
                let head = lines.choose(now, standing, &rows, HeadId::Memory);
                let (size, all) = match taken {
                    Some((taken, all)) if head == HeadId::MemoryCommit => {
                        ((ArgName::Size, bytes(taken)), all)
                    }
                    _ => ((ArgName::Free, bytes(first)), installed),
                };
                Some((head, Args::from([size, (ArgName::Total, bytes(all))])))
            }
            PerfView::Disk(_) => {
                let silent = match cause {
                    Some(Cause::Silent(seconds)) => Some(seconds),
                    _ => None,
                };
                // Here a reading that is missing now counts as missing.
                let [_, waits, count] = &self.minutes;
                let (waits, count) = (now.recent(waits), now.recent(count));
                let is_unknown = waits.is_none() || self.latency.is_none();
                let waits = waits.filter(|waits| *waits > 0.);
                let rests = count == Some(0.) && waits.is_none();
                let [limit, _] = look.wholes;
                let quick = limit? * limits.calm.latency_part;
                let is_fast = waits.is_some_and(|waits| waits < quick);
                let rows = [
                    (HeadId::DiskSilent, silent.is_some()),
                    (HeadId::DiskPlain, !is_normal && (rests || is_unknown)),
                    (
                        HeadId::DiskFast,
                        !is_over && first >= limits.calm.disk_active && is_fast,
                    ),
                    (HeadId::DiskNormal, is_normal),
                    (HeadId::Disk, self.latency.is_some()),
                ];
                let head = lines.first(now, standing, &rows, Some(HeadId::DiskPlain))?;
                let args = match head {
                    HeadId::DiskSilent => only((ArgName::Count, Arg::Count(silent?))),
                    HeadId::DiskFast | HeadId::Disk => {
                        let waits = waits.or(self.latency)?;
                        Args::from([pct, (ArgName::Latency, latency(waits))])
                    }
                    _ => only(pct),
                };
                Some((head, args))
            }
            PerfView::Nic(_) => {
                let rate = match cause {
                    Some(Cause::NetworkLoss(rate)) if rate >= limits.r11.loss_exit => Some(rate),
                    _ => None,
                };
                let full = match cause {
                    Some(Cause::NetworkFull { speed, link }) => Some((speed, link)),
                    _ => None,
                };
                let rows = [
                    (HeadId::NetworkFull, full.is_some()),
                    (HeadId::NetworkLoss, rate.is_some()),
                ];
                let head = lines.choose(now, standing, &rows, HeadId::Network);
                let args = match head {
                    HeadId::NetworkFull => {
                        let (speed, link) = full?;
                        Args::from([(ArgName::Speed, bits(speed)), (ArgName::Limit, bits(link))])
                    }
                    HeadId::NetworkLoss => only((ArgName::Pct, share(rate?))),
                    _ => Args::from([(ArgName::Down, bits(first)), (ArgName::Up, bits(second?))]),
                };
                Some((head, args))
            }
            PerfView::Gpu(_) => {
                let [whole, _] = look.wholes;
                let is_full = |(used, whole): &(f64, f64)| *used >= limits.r08.memory_exit * whole;
                let full = second.zip(whole).filter(is_full);
                let full = full.filter(|_| {
                    matches!(cause, Some(Cause::GraphicsMemory)) && first < limits.r08.load_exit
                });
                let rows = [
                    (HeadId::GraphicsMemory, is_over && full.is_some()),
                    (HeadId::GraphicsNormal, is_normal),
                ];
                let head = lines.choose(now, standing, &rows, HeadId::Graphics);
                let args = match full {
                    Some((used, whole)) if head == HeadId::GraphicsMemory => {
                        Args::from([(ArgName::Size, bytes(used)), (ArgName::Total, bytes(whole))])
                    }
                    _ => only(pct),
                };
                Some((head, args))
            }
        }
    }
}

/// The devices with a reading in this frame.
fn looks(now: &Now<'_>, calm: &Calm, nics_new: New, gpus_new: New) -> Vec<Look> {
    let limits = now.limits;
    let mut looks = Vec::new();
    if let Some((total, load)) = now.cpu.total.zip(now.cpu.load) {
        looks.push(Look {
            view: PerfView::Cpu,
            new: now.cpu.new,
            is_normal: Some(load < limits.calm.load && total < limits.r02.load),
            values: [Some(total), Some(load), None],
            wholes: [None; 2],
        });
    }
    if let Some((free, installed)) = now.mem.available.zip(now.mem.installed) {
        let is_normal = calm.of(Resource::Memory) == Side::Inside
            && free >= limits.r01.line(installed)
            && now.paging.is_none_or(|paging| paging < limits.r01.paging);
        let promised = now.mem.commit;
        looks.push(Look {
            view: PerfView::Memory,
            new: now.mem.new,
            is_normal: Some(is_normal),
            values: [Some(free), promised.map(|(used, _)| used), None],
            wholes: [Some(installed), promised.map(|(_, all)| all)],
        });
    }
    looks.extend(now.disks.iter().filter_map(|disk| of_disk(now, disk)));

    let default = now.frame.net.get();
    let default = default
        .and_then(|net| net.default_if.into_value())
        .flatten();
    let nics = now.frame.nics.get().into_iter().flatten();
    looks.extend(nics.filter_map(|nic| {
        let speed = |bytes: Sig<f32>| bytes.into_value().map(|bytes| f64::from(bytes) * 8.);
        let (down, up) = speed(nic.rx).zip(speed(nic.tx))?;
        let used = used(nic).filter(|_| default == Some(nic.id));
        Some(Look {
            view: PerfView::Nic(nic.id),
            new: nics_new,
            is_normal: used.map(|used| used < limits.r11.link_exit),
            values: [Some(down), Some(up), None],
            wholes: [None; 2],
        })
    }));

    let gpus = now.frame.gpus.get().into_iter().flatten();
    let gpus = gpus.filter(|gpu| gpu.kind == GpuKind::Gpu);
    looks.extend(gpus.filter_map(|gpu| of_card(now, gpu, gpus_new)));
    looks
}

fn of_disk(now: &Now<'_>, disk: &Disk) -> Option<Look> {
    let limits = now.limits;
    let active = disk.active?;
    let below = |part: f64| disk.latency.is_none_or(|waits| waits < part * disk.limit);
    let is_normal = (active < limits.calm.disk_active || below(limits.calm.latency_part))
        && active < limits.r03.active
        && below(1.);
    // Nobody waits for a drive that has no letter and no work for Windows.
    let is_judged = disk.fixed || disk.matters() || disk.letter.is_some();
    Some(Look {
        view: PerfView::Disk(disk.id),
        new: disk.new,
        is_normal: is_judged.then_some(is_normal),
        values: [Some(active), disk.latency, disk.ops],
        wholes: [Some(disk.limit), None],
    })
}

fn of_card(now: &Now<'_>, gpu: &GpuSample, new: New) -> Option<Look> {
    let limits = &now.limits.r08;
    let load = f64::from(gpu.load.value()?.get());
    let size = |value: Sig<u64>| value.into_value().map(|value| value as f64);
    let (used, total) = (size(gpu.dedicated), size(gpu.dedicated_total));
    let is_full = used.zip(total).is_some_and(|(used, total)| {
        total >= limits.memory_least_gb * GB && used >= limits.memory_exit * total
    });
    Some(Look {
        view: PerfView::Gpu(gpu.id),
        new,
        is_normal: Some(load < limits.load_exit && !is_full),
        values: [Some(load), used, None],
        wholes: [total, None],
    })
}

/// The part of the link that is used, in the direction that is used more.
fn used(nic: &NicSample) -> Option<f64> {
    let link = nic.link.into_value()?;
    let part = |bytes: f32, bits: u64| {
        let bits = bits as f64;
        (bits > 0.).then(|| f64::from(bytes) * 8. / bits)
    };
    let down = part(nic.rx.into_value()?, link.rx)?;
    let up = part(nic.tx.into_value()?, link.tx)?;
    Some(down.max(up))
}
