//! What stands below the sentence when the engine is not sure.

use super::{
    ActionId, ArgName, Args, Picture, Proof, ReasonId, Unsure, VariantId, Verdict,
    below::{self, Reasons},
    calm::{Calm, Resource},
    candidate::{bytes, latency, processes, share},
    math::seconds,
    reading::Now,
    track::Minute,
};
use crate::model::{Column, Mono, SignalId};

/// Keeps the line that stands there, and its numbers for a short time.
#[derive(Clone, Debug, Default)]
pub(super) struct Doubt {
    reasons: Reasons,
    shown: Option<(Proof, Mono)>,
}

/// What the rest of the engine knows in this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Known<'a> {
    pub(super) calm: &'a Calm,
    pub(super) missing: &'a [SignalId],
    /// The speed that the processor may have, as a share of the normal one.
    pub(super) speed: Option<f64>,
    /// A less important finding stands below the sentence.
    pub(super) also: bool,
}

impl Known<'_> {
    fn lacks_central(&self) -> bool {
        let mut central = Verdict::CENTRAL.iter();
        central.any(|id| self.missing.contains(id))
    }
}

impl Doubt {
    /// Nobody doubts any more.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn proof(&mut self, now: &Now<'_>, known: &Known<'_>, why: Unsure) -> Proof {
        let proof = match why {
            Unsure::Busy => self.busy(now, known),
            Unsure::Normal => self.normal(now, known),
            Unsure::Blind if known.lacks_central() => plain(ReasonId::UnsureMissing, None),
            Unsure::Blind => plain(ReasonId::UnsureBack, None),
        };
        let clock = now.clock;
        if let Some((shown, since)) = &self.shown
            && shown.reason == proof.reason
            && clock.since(*since) < seconds(now.limits.rank.numbers_s)
        {
            return shown.clone();
        }
        self.shown = Some((proof.clone(), clock.now));
        proof
    }

    /// The user says that the PC feels slow. Something can still be unusual, although no rule would
    /// report it.
    fn normal(&mut self, now: &Now<'_>, known: &Known<'_>) -> Proof {
        let slowed = known.speed.filter(|it| *it <= now.limits.r04.limit);
        let total = now.recent(&known.calm.total);
        let load = now.recent(&known.calm.load);
        let busy = now.limits.calm.load;
        let low = total.zip(load);
        let low = low.filter(|(total, load)| *total >= busy && *load < busy);
        let rows = [
            (ReasonId::UnsureSpeed, slowed.is_some()),
            (ReasonId::UnsureLow, low.is_some()),
            (ReasonId::UnsureAlso, known.also),
        ];
        let (variant, otherwise) = (VariantId::UnsureNormal, ReasonId::UnsureNormal);
        let reason = self.reasons.choose(now, variant, &rows, otherwise);
        let pct = match reason {
            ReasonId::UnsureSpeed => slowed,
            ReasonId::UnsureLow => low.map(|(total, _)| total),
            _ => None,
        };
        Proof {
            args: pct.map_or_else(Args::default, |pct| {
                Args::from([(ArgName::Pct, share(pct))])
            }),
            ..plain(reason, Some(processes(Some(Column::Cpu))))
        }
    }

    /// It names what was outside the calm limits for the longest time, and how it was then. "Right
    /// now" can be different already.
    fn busy(&mut self, now: &Now<'_>, known: &Known<'_>) -> Proof {
        let (clock, calm) = (now.clock, known.calm);
        let window = seconds(now.limits.states.busy_s);
        if calm.is_settled(clock, seconds(now.limits.rank.moment_s)) {
            // This has been true for a while already, so it does not wait once more.
            self.reasons = Reasons::default();
            return plain(ReasonId::UnsureOver, Some(processes(Some(Column::Cpu))));
        }
        let worst = calm.worst(clock, window);
        let mean = |minute: &Minute| minute.mean(clock.now, window);
        let most = now.apps.most_on_processor(clock.now, window);
        let is_one = most
            .zip(mean(&calm.total))
            .is_some_and(|((_, most), total)| most > 0.5 * total);
        let on_processor = worst == Some(Resource::Processor);
        let rows = [
            (ReasonId::UnsureCpuOne, on_processor && is_one),
            (ReasonId::UnsureCpu, on_processor),
            (ReasonId::UnsureDisk, worst == Some(Resource::Disk)),
            (ReasonId::UnsureMem, worst == Some(Resource::Memory)),
            (ReasonId::UnsureMissing, known.lacks_central()),
        ];
        let reasons = &mut self.reasons;
        let reason = reasons.first(now, VariantId::UnsureBusy, &rows, None);
        let found = reason.and_then(|reason| match reason {
            ReasonId::UnsureCpuOne | ReasonId::UnsureCpu => {
                let args = [(ArgName::Pct, share(mean(&calm.total)?))];
                let picture = below::apps_on_processor(now, now.recent(&calm.total), None);
                Some((reason, Args::from(args), Some(Column::Cpu), picture))
            }
            ReasonId::UnsureDisk => {
                let disk = calm.worst_disk(clock, window)?;
                let args = [
                    (ArgName::Pct, share(mean(&disk.active)?)),
                    (ArgName::Latency, latency(mean(&disk.latency)?)),
                ];
                let counted = below::disk_is_counted(now);
                let picture = if counted {
                    below::apps_on_disk(now, None)
                } else {
                    let (signal, minute) = (SignalId::DiskLatency, &disk.latency);
                    let waits = now.recent(minute).or_else(|| minute.last());
                    waits.map_or(Picture::None, |waits| {
                        below::series(now, signal, minute, latency, waits, disk.limit)
                    })
                };
                let sort = counted.then_some(Column::Disk);
                Some((reason, Args::from(args), sort, picture))
            }
            ReasonId::UnsureMem => {
                let free = (ArgName::Free, bytes(mean(&calm.free)?));
                let total = (ArgName::Total, bytes(calm.installed?));
                let is_free = now.recent(&calm.free);
                let picture = is_free.map(|free| below::apps_in_memory(now, free, None));
                Some((
                    reason,
                    Args::from([free, total]),
                    Some(Column::Memory),
                    picture.unwrap_or(Picture::None),
                ))
            }
            _ => None,
        });
        match found {
            Some((reason, args, sort, picture)) => Proof {
                reason,
                args,
                second: Some(processes(sort)),
                picture,
            },
            // If nothing was outside and it is not over, then a reading is missing.
            None => plain(ReasonId::UnsureMissing, Some(processes(Some(Column::Cpu)))),
        }
    }
}

fn plain(reason: ReasonId, second: Option<ActionId>) -> Proof {
    Proof {
        reason,
        args: Args::default(),
        second,
        picture: Picture::None,
    }
}
