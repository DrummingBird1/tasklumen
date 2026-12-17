//! Graphics cards, and processors for AI.

use super::{
    NOT_YET,
    counters::{Before, highest, in_ticks, temperature},
    held::{Held, Moment, Shared},
};
use crate::model::{
    EngineLoad, GpuId, GpuKind, GpuSample, Mono, Ratio, Row, Sec, Sig, Timed, Why,
    raw::{RawEngine, RawGpu, RawGpuMem, RawGpuSensors, RawTick},
};
use std::time::Duration;

#[derive(Debug)]
pub(super) struct Graphics {
    before: Before<Vec<RawGpu>>,
    cards: Held<Vec<Card>>,
    sensors: Held<Vec<RawGpuSensors>>,
    samples: Shared<Vec<GpuSample>>,
}

/// What a card did between two readings, and what it holds.
#[derive(Debug)]
struct Card {
    id: GpuId,
    kind: GpuKind,
    engines: Vec<EngineLoad>,
    memory: Sig<RawGpuMem>,
}

impl Graphics {
    pub(super) fn new() -> Self {
        Self {
            before: Before::default(),
            cards: Held::new(Row::Gpu),
            sensors: Held::new(Row::GpuSensors),
            samples: Shared::default(),
        }
    }

    pub(super) fn slept(&mut self) {
        self.before.forget();
    }

    pub(super) fn take(&mut self, raw: &RawTick) {
        if let Some(gpus) = &raw.gpus {
            let cards = gpus.data.as_ref().map_err(|why| *why).map(|now| {
                let before = self.before.replace(gpus.at, now.clone());
                let card = |gpu: &RawGpu| Card {
                    id: gpu.id,
                    kind: gpu.kind,
                    engines: loads(gpu, before.as_ref()),
                    memory: gpu.memory.and_then(possible),
                };
                let mut cards: Vec<_> = now.iter().map(card).collect();
                cards.sort_by_key(|card| card.id);
                cards
            });
            self.cards.keep(gpus.at, cards);
        }
        self.sensors.keep_new(&raw.gpu_sensors);
    }

    pub(super) fn section(&mut self, moment: Moment<'_>) -> Sec<Vec<GpuSample>> {
        let at = self.cards.at().unwrap_or(moment.now);
        let sample = |card: &Card| GpuSample {
            id: card.id,
            kind: card.kind,
            load: highest(
                card.engines.iter().map(|engine| engine.load),
                Why::NotSupported,
            ),
            engines: card.engines.clone(),
            dedicated: card.memory.map(|memory| memory.dedicated),
            dedicated_total: card.memory.map(|memory| memory.dedicated_total),
            shared: card.memory.map(|memory| memory.shared),
            temp: self.sensor(
                moment,
                at,
                card.id,
                |sensors| sensors.temp,
                |temp| temperature(temp.into()),
            ),
            fan_rpm: self.sensor(moment, at, card.id, |sensors| sensors.fan_rpm, Sig::Value),
            power: self.sensor(
                moment,
                at,
                card.id,
                |sensors| sensors.power,
                |power| Ratio::of(power.into(), 1000.),
            ),
        };
        let cards = self.cards.current(moment);
        let samples = cards.map(|cards| cards.iter().map(sample).collect());
        self.samples.section(at, samples)
    }

    fn sensor<T>(
        &self,
        moment: Moment<'_>,
        at: Mono,
        card: GpuId,
        read: fn(&RawGpuSensors) -> u32,
        value: impl FnOnce(u32) -> Sig<T>,
    ) -> Timed<T> {
        self.sensors.timed(moment, at, |sensors| {
            // A driver that does not know a value leaves it at 0, or says nothing at all.
            match sensors.iter().find(|sensors| sensors.id == card).map(read) {
                None | Some(0) => Sig::Unavailable(Why::NotSupported),
                Some(number) => value(number),
            }
        })
    }
}

/// The load of every engine since the reading before.
fn loads(now: &RawGpu, before: Option<&(Vec<RawGpu>, Duration)>) -> Vec<EngineLoad> {
    let same = |other: &&RawGpu| {
        let kinds = other.engines.iter().map(|engine| engine.kind);
        other.id == now.id && kinds.eq(now.engines.iter().map(|engine| engine.kind))
    };
    let before = before.and_then(|(cards, wall)| Some((cards.iter().find(same)?, wall)));
    let load = |(place, engine): (usize, &RawEngine)| {
        let load = engine.running.and_then(|now| {
            let grown = before.and_then(|(card, wall)| {
                let before = card.engines[place].running.into_value()?;
                Some((now.0.checked_sub(before.0)?, *wall))
            });
            match grown {
                Some((grown, wall)) => Ratio::of(grown as f64, in_ticks(wall)),
                None => Sig::Unavailable(NOT_YET),
            }
        });
        EngineLoad {
            kind: engine.kind,
            load,
        }
    };
    now.engines.iter().enumerate().map(load).collect()
}

/// A card without memory of its own has 0 of it in total. Nothing is in use there then.
fn possible(memory: RawGpuMem) -> Sig<RawGpuMem> {
    if memory.dedicated_total > 0 && memory.dedicated > memory.dedicated_total {
        Sig::Unavailable(Why::SourceFailed)
    } else {
        Sig::Value(memory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeciC, EngineKind, Pace, Ticks, Timetable, raw::Reading};

    const SECOND: u64 = 10_000_000;

    fn gpu(id: u64, running: &[Option<u64>]) -> RawGpu {
        let engine = |ticks: &Option<u64>| RawEngine {
            kind: EngineKind::Graphics,
            running: Sig::from_option(ticks.map(Ticks), Why::SourceFailed),
        };
        RawGpu {
            id: GpuId(id),
            kind: GpuKind::Gpu,
            engines: running.iter().map(engine).collect(),
            memory: Sig::Value(RawGpuMem {
                dedicated: 3,
                dedicated_total: 2,
                shared: 1,
            }),
        }
    }

    fn look(graphics: &mut Graphics, now: u64) -> Vec<GpuSample> {
        let mut table = Timetable::idle(Mono(0));
        for row in [Row::Gpu, Row::GpuSensors] {
            table.set(Mono(0), row, Pace::Every(Duration::from_secs(1)));
        }
        let moment = Moment {
            now: Mono(now),
            filetime: 0,
            table: &table,
        };
        graphics.section(moment).get().unwrap().clone()
    }

    fn read(graphics: &mut Graphics, now: u64, gpus: Vec<RawGpu>) -> Vec<GpuSample> {
        graphics.take(&RawTick {
            gpus: Some(Reading {
                at: Mono(now),
                data: Ok(gpus),
            }),
            ..Default::default()
        });
        look(graphics, now)
    }

    #[test]
    fn the_busiest_engine_is_the_load_of_the_card() {
        let mut graphics = Graphics::new();
        let first = read(&mut graphics, 1000, vec![gpu(1, &[Some(0), Some(0), None])]);
        assert_eq!(first[0].load, Sig::Unavailable(Why::SourceFailed));
        assert_eq!(first[0].engines[0].load, Sig::Unavailable(NOT_YET));
        let next = vec![gpu(1, &[Some(SECOND / 4), Some(SECOND / 2), None])];
        let second = read(&mut graphics, 2000, next);
        assert_eq!(second[0].load, Ratio::of(1., 2.));
        assert_eq!(second[0].engines[0].load, Ratio::of(1., 4.));
        assert_eq!(
            second[0].engines[2].load,
            Sig::Unavailable(Why::SourceFailed)
        );
        // An engine cannot work longer than the time that has passed.
        let wrong = vec![gpu(1, &[Some(9 * SECOND), Some(0), None])];
        let third = read(&mut graphics, 3000, wrong);
        assert_eq!(
            third[0].engines[0].load,
            Sig::Unavailable(Why::SourceFailed)
        );
        assert_eq!(third[0].engines[1].load, Sig::Unavailable(NOT_YET));
    }

    #[test]
    fn a_card_whose_driver_started_again_is_a_new_one() {
        let mut graphics = Graphics::new();
        read(&mut graphics, 1000, vec![gpu(1, &[Some(0)])]);
        let other = read(&mut graphics, 2000, vec![gpu(7, &[Some(SECOND)])]);
        assert_eq!(other[0].load, Sig::Unavailable(NOT_YET));
        let more = read(
            &mut graphics,
            3000,
            vec![gpu(7, &[Some(SECOND), Some(SECOND)])],
        );
        assert_eq!(more[0].load, Sig::Unavailable(NOT_YET));
    }

    #[test]
    fn what_the_driver_does_not_know_is_missing() {
        let mut graphics = Graphics::new();
        let cards = read(&mut graphics, 1000, vec![gpu(2, &[]), gpu(1, &[])]);
        assert_eq!(cards[0].id, GpuId(1));
        // More memory in use than there is.
        assert_eq!(cards[0].dedicated, Sig::Unavailable(Why::SourceFailed));
        assert_eq!(cards[0].temp, Timed::missing(Mono(1000), NOT_YET));
        graphics.take(&RawTick {
            gpu_sensors: Some(Reading {
                at: Mono(1200),
                data: Ok(vec![RawGpuSensors {
                    id: GpuId(1),
                    temp: 615,
                    fan_rpm: 0,
                    power: 2500,
                }]),
            }),
            ..Default::default()
        });
        let cards = look(&mut graphics, 1300);
        assert_eq!(cards[0].temp, Timed::new(Mono(1200), DeciC(615)));
        assert_eq!(cards[0].fan_rpm.val, Sig::Unavailable(Why::NotSupported));
        assert_eq!(cards[0].power.val, Sig::Unavailable(Why::SourceFailed));
        assert_eq!(cards[1].temp.val, Sig::Unavailable(Why::NotSupported));

        graphics.take(&RawTick {
            gpu_sensors: Some(Reading {
                at: Mono(3200),
                data: Ok(vec![RawGpuSensors {
                    id: GpuId(1),
                    temp: 700,
                    fan_rpm: 1450,
                    power: 400,
                }]),
            }),
            ..Default::default()
        });
        let cards = look(&mut graphics, 3300);
        assert_eq!(cards[0].fan_rpm, Timed::new(Mono(3200), 1450));
    }
}
