//! Processor, memory, power and heat.

#[cfg(test)]
mod tests;

use super::{
    NOT_YET,
    counters::{Before, combine, highest, lowest, rates, share_left, temperature},
    held::{Held, Moment, Shared},
    processes::Processes,
};
use crate::model::{
    CpuSample, MemSample, Mhz, Mono, PowerMode, PowerSample, PowerSource, Ratio, Row, Sec, Sig,
    ThermalSample, ThermalZone, Ticks, Timed, Why,
    raw::{
        RawCpu, RawLp, RawMem, RawPageCounters, RawPaging, RawProcessorPower, RawThermalZone,
        RawTick,
    },
};
use std::sync::Arc;

#[derive(Debug)]
pub(super) struct System {
    lps: Before<Vec<RawLp>>,
    load: Held<Load>,
    paging: Before<RawPaging>,
    memory: Held<Memory>,
    page_counters: Held<RawPageCounters>,
    speeds: Held<Vec<RawProcessorPower>>,
    heat: Held<Arc<ThermalSample>>,
    mode: Held<PowerMode>,
    source: Held<PowerSource>,
    cpu_sample: Shared<CpuSample>,
    mem_sample: Shared<MemSample>,
    power_sample: Shared<PowerSample>,
}

impl System {
    pub(super) fn new() -> Self {
        Self {
            lps: Before::default(),
            load: Held::new(Row::Fast),
            paging: Before::default(),
            memory: Held::new(Row::Fast),
            page_counters: Held::new(Row::PagePdh),
            speeds: Held::new(Row::Limit),
            heat: Held::new(Row::Limit),
            mode: Held::new(Row::Push),
            source: Held::new(Row::Minute),
            cpu_sample: Shared::default(),
            mem_sample: Shared::default(),
            power_sample: Shared::default(),
        }
    }

    pub(super) fn slept(&mut self) {
        self.lps.forget();
        self.paging.forget();
    }

    pub(super) fn take(&mut self, raw: &RawTick) {
        if let Some(cpu) = &raw.cpu {
            let load = cpu.data.as_ref().map_err(|why| *why).and_then(|now| {
                if now.per_lp.is_empty() {
                    return Err(Why::SourceFailed);
                }
                let before = self.lps.replace(cpu.at, now.per_lp.clone());
                Ok(before.map_or(Load::missing(NOT_YET), |(before, _)| {
                    Load::between(&now.per_lp, &before)
                }))
            });
            self.load.keep(cpu.at, load);
        }
        if let Some(mem) = &raw.mem {
            let memory = mem.data.and_then(|now| {
                if now.total == 0 || now.available > now.total {
                    return Err(Why::SourceFailed);
                }
                let paging = now.paging.and_then(|paging| {
                    let counters = |paging: RawPaging| {
                        [paging.read_ops, paging.pages_read, paging.pages_written].map(u64::from)
                    };
                    match self.paging.replace(mem.at, paging) {
                        Some((before, wall)) => rates(counters(paging), counters(before), wall),
                        None => Sig::Unavailable(NOT_YET),
                    }
                });
                Ok(Memory { now, paging })
            });
            self.memory.keep(mem.at, memory);
        }
        if let Some(zones) = &raw.thermal_zones {
            let sample = zones.data.as_ref().map(|zones| thermal_sample(zones));
            self.heat.share(zones.at, sample.map_err(|why| *why));
        }
        self.page_counters.keep_new(&raw.page_counters);
        self.speeds.keep_new(&raw.processor_power);
        self.mode.keep_new(&raw.power_mode);
        self.source.keep_new(&raw.power_source);
    }

    /// The speed compared with the base speed of the processor; it can be above 1.
    pub(super) fn performance(&self, moment: Moment<'_>) -> Sig<f32> {
        let counters = self.page_counters.current(moment);
        counters.and_then(|counters| counters.performance.and_then(plain_share))
    }

    pub(super) fn cpu(&mut self, moment: Moment<'_>, processes: &Processes) -> Sec<CpuSample> {
        let at = self.load.at().unwrap_or(moment.now);
        let sample = self.load.current(moment).map(|load| CpuSample {
            total: load.total,
            kernel: load.kernel,
            interrupts: load.interrupts,
            interrupts_lp: load.interrupts_lp,
            per_lp: load.per_lp.clone(),
            idle_prio: processes.idle_prio(moment, at),
            utility: self.page_counters.timed(moment, at, |counters| {
                counters.utility.and_then(plain_share)
            }),
            mhz: self.speed(moment, at),
            limit: self.speeds.timed(moment, at, |lps| speed_limit(lps)),
            counts: processes.counts(moment, at),
            uptime_ms: at.0,
        });
        self.cpu_sample.section(at, sample)
    }

    /// The real speed, or what the power management asked for while nobody measures it.
    fn speed(&self, moment: Moment<'_>, part: Mono) -> Timed<Mhz> {
        let base = self.speeds.current(moment);
        let base = base.and_then(|lps| average(lps.iter().map(|lp| lp.max_mhz)));
        let measured = self.page_counters.timed(moment, part, |counters| {
            let performance = counters.performance.and_then(plain_share);
            let speed = performance.and_then(|performance| base.map(|base| base * performance));
            // A broken counter can give a share so large that the speed is no number at all.
            speed.and_then(|mhz| match mhz.is_finite() {
                true => Sig::Value(mhz),
                false => Sig::Unavailable(Why::SourceFailed),
            })
        });
        if let Sig::Value(value) = measured.val {
            let nominal = false;
            return Timed::new(measured.at, Mhz { value, nominal });
        }
        self.speeds.timed(moment, part, |lps| {
            let nominal = true;
            average(lps.iter().map(|lp| lp.current_mhz)).map(|value| Mhz { value, nominal })
        })
    }

    pub(super) fn mem(&mut self, moment: Moment<'_>, processes: &Processes) -> Sec<MemSample> {
        let at = self.memory.at().unwrap_or(moment.now);
        let sample = self
            .memory
            .current(moment)
            .map(|Memory { now, paging }| MemSample {
                total: now.total,
                available: now.available,
                commit: now.commit,
                commit_limit: now.commit_limit,
                page_reads: paging.map(|[reads, ..]| reads),
                pages: paging.map(|[_, pages_read, pages_written]| pages_read + pages_written),
                composition: self
                    .page_counters
                    .timed(moment, at, |counters| counters.memory),
                compressed: processes.compressed(moment, at),
                paged_pool: now.paged_pool,
                nonpaged_pool: now.nonpaged_pool,
            });
        self.mem_sample.section(at, sample)
    }

    pub(super) fn thermal(&self, moment: Moment<'_>) -> Sec<ThermalSample> {
        self.heat.section(moment)
    }

    pub(super) fn power(&mut self, moment: Moment<'_>) -> Sec<PowerSample> {
        let Some(at) = self.mode.at().max(self.source.at()) else {
            return Sec::missing(moment.now, NOT_YET);
        };
        let sample = PowerSample {
            mode: self.mode.current(moment).map(|mode| *mode),
            source: self.source.current(moment).map(|source| *source),
        };
        self.power_sample.section(at, Sig::Value(sample))
    }
}

/// Shares of the time between two readings.
#[derive(Clone, Debug)]
struct Load {
    total: Sig<Ratio>,
    kernel: Sig<Ratio>,
    interrupts: Sig<Ratio>,
    interrupts_lp: Sig<Ratio>,
    per_lp: Sig<Vec<Ratio>>,
}

impl Load {
    fn missing(why: Why) -> Self {
        Self {
            total: Sig::Unavailable(why),
            kernel: Sig::Unavailable(why),
            interrupts: Sig::Unavailable(why),
            interrupts_lp: Sig::Unavailable(why),
            per_lp: Sig::Unavailable(why),
        }
    }

    fn between(now: &[RawLp], before: &[RawLp]) -> Self {
        let spent = now
            .iter()
            .zip(before)
            .map(|(now, before)| spent(now, before));
        let Some(spent) = spent.collect::<Option<Vec<_>>>() else {
            return Self::missing(NOT_YET);
        };
        if now.len() != before.len() {
            return Self::missing(NOT_YET);
        }
        let all = spent.iter().copied().fold(RawLp::default(), add);
        let busy = |lp: &RawLp| share_left(whole(lp), lp.idle.0, whole(lp));
        let interrupts = |lp: &RawLp| {
            let time = lp.dpc.0.saturating_add(lp.interrupt.0);
            Ratio::of(time as f64, whole(lp) as f64)
        };
        let per_lp: Result<_, _> = spent.iter().map(|lp| busy(lp).into_result()).collect();
        Self {
            total: busy(&all),
            kernel: share_left(all.kernel.0, all.idle.0, whole(&all)),
            interrupts: interrupts(&all),
            interrupts_lp: highest(spent.iter().map(interrupts), NOT_YET),
            per_lp: per_lp.into(),
        }
    }
}

/// `None` if a counter went backwards.
fn spent(now: &RawLp, before: &RawLp) -> Option<RawLp> {
    let since = |now: Ticks, before: Ticks| now.0.checked_sub(before.0).map(Ticks);
    Some(RawLp {
        idle: since(now.idle, before.idle)?,
        kernel: since(now.kernel, before.kernel)?,
        user: since(now.user, before.user)?,
        dpc: since(now.dpc, before.dpc)?,
        interrupt: since(now.interrupt, before.interrupt)?,
    })
}

fn add(one: RawLp, other: RawLp) -> RawLp {
    let sum = |one: Ticks, other: Ticks| Ticks(one.0.saturating_add(other.0));
    RawLp {
        idle: sum(one.idle, other.idle),
        kernel: sum(one.kernel, other.kernel),
        user: sum(one.user, other.user),
        dpc: sum(one.dpc, other.dpc),
        interrupt: sum(one.interrupt, other.interrupt),
    }
}

/// The time of the kernel includes the time in which there was nothing to do.
fn whole(lp: &RawLp) -> u64 {
    lp.kernel.0.saturating_add(lp.user.0)
}

/// The time of all logical processors together, since Windows started.
#[derive(Clone, Copy, Debug)]
pub(super) struct CpuTime {
    pub(super) processors: usize,
    sum: RawLp,
}

impl CpuTime {
    pub(super) fn of(cpu: &RawCpu) -> Option<Self> {
        (!cpu.per_lp.is_empty()).then(|| Self {
            processors: cpu.per_lp.len(),
            sum: cpu.per_lp.iter().copied().fold(RawLp::default(), add),
        })
    }

    /// The share of the time in which the processors worked.
    pub(super) fn busy_since(&self, before: &Self) -> Sig<Ratio> {
        match spent(&self.sum, &before.sum) {
            Some(spent) if self.processors == before.processors => {
                share_left(whole(&spent), spent.idle.0, whole(&spent))
            }
            _ => Sig::Unavailable(NOT_YET),
        }
    }
}

#[derive(Debug)]
struct Memory {
    now: RawMem,
    /// Per second: read operations, pages read, pages written.
    paging: Sig<[f32; 3]>,
}

/// Percent to a share that can be above 1.
fn plain_share(percent: f32) -> Sig<f32> {
    let share = percent / 100.;
    if share.is_finite() && share >= 0. {
        Sig::Value(share)
    } else {
        Sig::Unavailable(Why::SourceFailed)
    }
}

/// Windows leaves a speed at 0 if it does not know it.
fn average(speeds: impl Iterator<Item = u32>) -> Sig<f32> {
    let (sum, count) = speeds
        .filter(|mhz| *mhz > 0)
        .fold((0., 0.), |(sum, count), mhz| {
            (sum + f64::from(mhz), count + 1.)
        });
    if count > 0. {
        Sig::Value((sum / count) as f32)
    } else {
        Sig::Unavailable(Why::NotSupported)
    }
}

/// One processor that may run at full speed is enough: Windows slows down some of them to save
/// power, also when nothing is wrong.
fn speed_limit(lps: &[RawProcessorPower]) -> Sig<Ratio> {
    let known = lps.iter().filter(|lp| lp.max_mhz > 0 && lp.limit_mhz > 0);
    let limits = known.map(|lp| Ratio::of(lp.limit_mhz.into(), lp.max_mhz.into()));
    highest(limits, Why::NotSupported)
}

fn thermal_sample(zones: &[RawThermalZone]) -> ThermalSample {
    let limits = zones.iter().map(|zone| {
        let percent = zone.limit_percent;
        percent.and_then(|percent| Ratio::of(percent.into(), 100.))
    });
    let reasons = zones.iter().map(|zone| zone.reason);
    let mut shown: Vec<ThermalZone> = zones
        .iter()
        .map(|zone| ThermalZone {
            name: zone.name.clone(),
            // The firmware works with 273.2 and not with 273.15 degrees.
            temp: zone
                .temp
                .and_then(|kelvin| temperature(i64::from(kelvin) - 2732)),
        })
        .collect();
    shown.sort_by(|one, other| one.name.cmp(&other.name));
    ThermalSample {
        limit: lowest(limits, Why::NotSupported),
        reason: combine(reasons, Why::NotSupported, |one, other| one | other),
        zones: shown,
    }
}
