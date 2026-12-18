//! Graphics cards, and processors for AI: load, memory and sensors.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    rounds::Turn,
    shared::{Role, Shared},
    win::{
        devnode::{DevNode, interfaces},
        gpu::{self, Card},
    },
};
use std::{sync::Arc, time::Duration};
use tasklumen_core::model::{
    Collector, EngineKind, GpuId, GpuInfo, GpuKind, Mono, Row, Sig, SignalId, SignalSet, Ticks,
    Why,
    raw::{RawEngine, RawGpu, RawGpuMem, RawGpuSensors, RawTick, Reading},
};
use windows::{
    Wdk::Graphics::Direct3D::{
        DXGK_ENGINE_TYPE, DXGK_ENGINE_TYPE_3D, DXGK_ENGINE_TYPE_COPY,
        DXGK_ENGINE_TYPE_VIDEO_DECODE, DXGK_ENGINE_TYPE_VIDEO_ENCODE,
        DXGK_ENGINE_TYPE_VIDEO_PROCESSING,
    },
    Win32::Devices::{
        Display::GUID_DISPLAY_DEVICE_ARRIVAL,
        Properties::{
            DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverVersion,
            DEVPKEY_Device_FriendlyName, DEVPKEY_Device_LocationInfo,
        },
    },
    core::GUID,
};

/// The names of the cards go to [`crate::shared::Shared::change_statics`].
pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Gpu,
    role: Role::Device,
    rows: &[Row::Gpu],
    signals: SignalSet::of(&[
        SignalId::GpuLoad,
        SignalId::GpuDedicated,
        SignalId::GpuDedicatedTotal,
    ]),
    changes: &[],
    early: true,
    on_bell: false,
    make: &|| Box::<Gpus>::default(),
};

pub(crate) const SENSORS: Entry = Entry {
    collector: Collector::GpuSensors,
    role: Role::Device,
    rows: &[Row::GpuSensors],
    signals: SignalSet::of(&[SignalId::GpuTemp, SignalId::GpuFan, SignalId::GpuPower]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::new(Sensors),
};

const LIST: Source = Source::part(Collector::Gpu, 1);
const NAMES: Source = Source::part(Collector::Gpu, 2);

/// A card can be plugged in, and a driver that starts again gives its card a new number.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Gpus {
    cards: Vec<Known>,
    /// When the list was made.
    looked: Option<Mono>,
    named: bool,
}

#[derive(Clone, Debug)]
struct Known {
    id: GpuId,
    kind: GpuKind,
    engines: Vec<(EngineKind, Arc<str>)>,
    /// Parts of memory.
    segments: u32,
    /// Bytes of its own.
    memory: Sig<u64>,
}

impl Collect for Gpus {
    fn collect(&mut self, turn: &Turn<'_>) {
        let now = turn.shared().clock.now();
        if self.looked.is_none_or(|at| now.since(at) >= LOOK_AGAIN) {
            let Some(Reading { at, data }) = turn.run(LIST, Card::all) else {
                return;
            };
            match data {
                Ok(all) => {
                    let Some(cards) = known(turn, &all) else {
                        return;
                    };
                    self.know(cards, at, turn.shared());
                }
                Err(why) => {
                    let gpus = Some(Reading { at, data: Err(why) });
                    turn.put(RawTick {
                        gpus,
                        ..RawTick::default()
                    });
                    return;
                }
            }
        }
        let mut at = now;
        let mut gpus = Vec::with_capacity(self.cards.len());
        for card in &self.cards {
            // Each card has its own source: a driver that hangs does not stop the others.
            let source = Source::of(Collector::Gpu, card.id.0);
            let Some(reading) = turn.run(source, || card.read()) else {
                return;
            };
            at = reading.at;
            gpus.push(reading.data.unwrap_or_else(|why| {
                self.looked = None;
                card.without(why)
            }));
        }
        turn.put(RawTick {
            gpus: Some(Reading { at, data: Ok(gpus) }),
            ..RawTick::default()
        });
        // It asks the device manager, which is too slow for the start.
        if !self.named && turn.orders().settled.is_some() {
            self.named = true;
            let names = turn.run(NAMES, names).and_then(|reading| reading.data.ok());
            let names = names.unwrap_or_default();
            turn.shared().change_statics(|statics| {
                for card in &mut statics.gpus {
                    if let Some((_, name)) = names.iter().find(|(id, _)| *id == card.id) {
                        name.clone().write(card);
                    }
                }
            });
        }
    }
}

impl Gpus {
    fn know(&mut self, cards: Vec<Known>, at: Mono, shared: &Shared) {
        self.looked = Some(at);
        let ids = |cards: &[Known]| cards.iter().map(|card| card.id).collect::<Vec<_>>();
        let is_new = ids(&cards) != ids(&self.cards);
        self.cards = cards;
        if is_new {
            self.named = false;
            shared.change_statics(|statics| {
                statics.gpus = self.cards.iter().map(Known::info).collect();
            });
        }
    }
}

impl Known {
    fn of(card: &Card) -> Result<Option<Self>, Why> {
        let nature = card.nature()?;
        if !nature.hardware || !(nature.renders || nature.only_computes) {
            return Ok(None);
        }
        let (engines, segments) = gpu::parts_of(card.luid)?;
        let engine = |number| {
            let (kind, name) = card.engine(number).unwrap_or_default();
            let kind = engine_kind(kind, &name);
            // Windows has a name for all the others.
            let name = if kind == EngineKind::Other { &name } else { "" };
            (kind, Arc::from(name))
        };
        Ok(Some(Self {
            id: GpuId(card.luid),
            kind: if nature.only_computes {
                GpuKind::Npu
            } else {
                GpuKind::Gpu
            },
            engines: (0..engines).map(engine).collect(),
            segments,
            memory: card.memory_size().into(),
        }))
    }

    fn read(&self) -> Result<RawGpu, Why> {
        let running = |((kind, _), number): (&(EngineKind, _), u32)| {
            let running = gpu::running_time(self.id.0, number).map(Ticks);
            (*kind, running)
        };
        let engines: Vec<_> = self.engines.iter().zip(0..).map(running).collect();
        // One engine can refuse. If all do, the card is gone.
        if let Some((_, Err(why))) = engines.first()
            && engines.iter().all(|(_, running)| running.is_err())
        {
            return Err(*why);
        }
        let in_use = gpu::memory_in_use(self.id.0, self.segments);
        let engine = |(kind, running): (EngineKind, Result<_, _>)| RawEngine {
            kind,
            running: running.into(),
        };
        Ok(RawGpu {
            id: self.id,
            kind: self.kind,
            engines: engines.into_iter().map(engine).collect(),
            memory: self.memory.and_then(|dedicated_total| {
                let in_use = in_use.map(|in_use| RawGpuMem {
                    dedicated_total,
                    ..in_use
                });
                in_use.into()
            }),
        })
    }

    /// Windows did not answer.
    fn without(&self, why: Why) -> RawGpu {
        let running = Sig::Unavailable(why);
        let engine = |(kind, _): &(EngineKind, _)| RawEngine {
            kind: *kind,
            running,
        };
        RawGpu {
            id: self.id,
            kind: self.kind,
            engines: self.engines.iter().map(engine).collect(),
            memory: Sig::Unavailable(why),
        }
    }

    fn info(&self) -> GpuInfo {
        let mut info = GpuInfo {
            id: self.id,
            kind: self.kind,
            engines: self.engines.clone(),
            name: Sig::Unavailable(Why::NotSampledYet),
            driver_version: Sig::Unavailable(Why::NotSampledYet),
            driver_date: Sig::Unavailable(Why::NotSampledYet),
            location: Sig::Unavailable(Why::NotSampledYet),
            directx: Sig::Unavailable(Why::NotSampledYet),
        };
        if self.kind == GpuKind::Npu {
            info.directx = Sig::Unavailable(Why::NotSupported);
        }
        info
    }
}

/// Asks each card by itself. If the driver of one hangs, the next thread leaves that card out, and
/// the others still get into the list. `None`: the turn is over.
fn known(turn: &Turn<'_>, all: &[Card]) -> Option<Vec<Known>> {
    let mut cards = Vec::with_capacity(all.len());
    for card in all {
        let source = Source::of(Collector::Gpu, card.luid);
        let reading = turn.run(source, || Known::of(card))?;
        // A card that goes away at this moment is left out too.
        cards.extend(reading.data.ok().flatten());
    }
    cards.sort_by_key(|card| card.id);
    Some(cards)
}

fn engine_kind(kind: DXGK_ENGINE_TYPE, name: &str) -> EngineKind {
    match kind {
        DXGK_ENGINE_TYPE_3D => EngineKind::Graphics,
        DXGK_ENGINE_TYPE_COPY => EngineKind::Copy,
        DXGK_ENGINE_TYPE_VIDEO_DECODE => EngineKind::VideoDecode,
        DXGK_ENGINE_TYPE_VIDEO_ENCODE => EngineKind::VideoEncode,
        DXGK_ENGINE_TYPE_VIDEO_PROCESSING => EngineKind::VideoProcessing,
        _ => engine_named(name),
    }
}

/// Drivers give an engine for calculations only a name.
pub(super) fn engine_named(name: &str) -> EngineKind {
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|letter| letter.to_ascii_lowercase())
        .collect();
    let kinds = [
        ("3d", EngineKind::Graphics),
        ("compute", EngineKind::Compute),
        ("copy", EngineKind::Copy),
        ("videodecode", EngineKind::VideoDecode),
        ("videoencode", EngineKind::VideoEncode),
        ("videoprocessing", EngineKind::VideoProcessing),
    ];
    let known = kinds.iter().find(|(begin, _)| name.starts_with(begin));
    known.map_or(EngineKind::Other, |(_, kind)| *kind)
}

/// What the device manager and DirectX know about a card.
#[derive(Clone, Debug)]
struct Names {
    name: Sig<Arc<str>>,
    driver_version: Sig<Arc<str>>,
    driver_date: Sig<i64>,
    location: Sig<Arc<str>>,
    directx: Sig<Arc<str>>,
}

impl Names {
    fn write(self, card: &mut GpuInfo) {
        card.name = self.name;
        card.driver_version = self.driver_version;
        card.driver_date = self.driver_date;
        card.location = self.location;
        card.directx = self.directx;
    }
}

fn names() -> Result<Vec<(GpuId, Names)>, Why> {
    /// From `ntddvdeo.h`. Processors for AI are in this list.
    const COMPUTE: GUID = GUID::from_u128(0x1024e4c9_47c9_48d3_b4a8_f9df78523b53);
    let mut paths = interfaces(&GUID_DISPLAY_DEVICE_ARRIVAL)?;
    paths.extend(interfaces(&COMPUTE).unwrap_or_default());
    let levels = directx_levels();
    let names = |path: &String| {
        let card = Card::of_interface(path)?;
        let node = DevNode::of_interface(path)?;
        let text = |key| Sig::from(node.text(key)).map(Arc::from);
        let name = node.text(&DEVPKEY_Device_FriendlyName);
        let name = name.or_else(|_| node.text(&DEVPKEY_Device_DeviceDesc));
        let level = levels.iter().find(|level| level.0 == card.luid);
        let names = Names {
            name: Sig::from(name).map(Arc::from),
            driver_version: text(&DEVPKEY_Device_DriverVersion),
            driver_date: node.time(&DEVPKEY_Device_DriverDate).map(unix).into(),
            location: text(&DEVPKEY_Device_LocationInfo),
            directx: Sig::from_option(level.map(|level| level.1.clone()), Why::NotSupported),
        };
        Ok::<_, Why>((GpuId(card.luid), names))
    };
    Ok(paths.iter().filter_map(|path| names(path).ok()).collect())
}

/// Windows notes what each card can do. Asking the card itself would load its whole driver into
/// this process.
fn directx_levels() -> Vec<(u64, Arc<str>)> {
    let Ok(key) = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\DirectX") else {
        return Vec::new();
    };
    let level = |name: String| {
        let card = key.open(name).ok()?;
        let luid = card.get_u64("AdapterLuid").ok()?;
        let level = card.get_u32("MaxD3D12FeatureLevel").ok()?;
        Some((luid, directx_name(level)?.into()))
    };
    key.keys()
        .map(|names| names.filter_map(level).collect())
        .unwrap_or_default()
}

/// Such as `12 (FL 12.1)`, the way Task Manager writes it.
fn directx_name(level: u32) -> Option<String> {
    let (major, minor) = (level >> 12, level >> 8 & 0xF);
    (9..=15)
        .contains(&major)
        .then(|| format!("12 (FL {major}.{minor})"))
}

/// Seconds since 1970, from the 100 ns units since 1601 of Windows.
fn unix(time: u64) -> i64 {
    const FROM_1601_TO_1970: i64 = 11_644_473_600;
    i64::try_from(time.div_euclid(10_000_000))
        .unwrap_or(i64::MAX)
        .saturating_sub(FROM_1601_TO_1970)
}

struct Sensors;

impl Collect for Sensors {
    fn collect(&mut self, turn: &Turn<'_>) {
        let mut answers = Vec::new();
        let mut at = turn.shared().clock.now();
        let mut failure = None;
        for card in &turn.shared().statics().gpus {
            let source = Source::of(Collector::GpuSensors, card.id.0);
            let Some(reading) = turn.run(source, || sensors(card.id)) else {
                return;
            };
            at = reading.at;
            match reading.data {
                Ok(sensors) => answers.push(sensors),
                Err(why) => failure = Some(why),
            }
        }
        let data = match failure {
            Some(why) if answers.is_empty() => Err(why),
            _ => Ok(answers),
        };
        turn.put(RawTick {
            gpu_sensors: Some(Reading { at, data }),
            ..RawTick::default()
        });
    }
}

fn sensors(id: GpuId) -> Result<RawGpuSensors, Why> {
    let sensors = Card::open(id.0)?.sensors()?;
    Ok(RawGpuSensors {
        id,
        temp: sensors.Temperature,
        fan_rpm: sensors.FanRPM,
        power: sensors.Power,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machines of GitHub have no graphics card.
    #[test]
    fn the_cards_of_this_pc_count_their_work() {
        let all = Card::all().unwrap();
        let known = all.iter().filter_map(|card| Known::of(card).unwrap());
        let cards: Vec<_> = known.collect();
        let names = names().unwrap();
        for card in &cards {
            let now = card.read().unwrap();
            assert_eq!(now.engines.len(), card.engines.len());
            // A single engine can refuse while it sleeps; it is shown as missing then. The engine
            // that draws always answers.
            assert!(
                now.engines
                    .iter()
                    .filter(|e| e.kind == EngineKind::Graphics)
                    .all(|e| e.running.value().is_some()),
                "{now:?}"
            );
            assert!(
                now.engines.iter().any(|e| e.running.value().is_some()),
                "{now:?}"
            );
            let memory = now.memory.into_value().unwrap();
            assert!(
                memory.dedicated_total == 0 || memory.dedicated <= memory.dedicated_total,
                "{memory:?}"
            );
            let (_, names) = names.iter().find(|(id, _)| *id == card.id).unwrap();
            assert!(names.name.value().is_some() && names.driver_date.value().is_some());
            sensors(card.id).unwrap();
        }
    }

    #[test]
    fn an_engine_for_calculations_has_only_a_name() {
        let kind = |kind, name| engine_kind(DXGK_ENGINE_TYPE(kind), name);
        assert_eq!(kind(0, "Compute_0"), EngineKind::Compute);
        assert_eq!(kind(1, "3D"), EngineKind::Graphics);
        assert_eq!(kind(0, "VR"), EngineKind::Other);
        assert_eq!(engine_named("VideoDecode"), EngineKind::VideoDecode);
        assert_eq!(engine_named("video decode 1"), EngineKind::VideoDecode);
    }

    #[test]
    fn numbers_of_windows_become_text_and_time() {
        assert_eq!(directx_name(49_664).as_deref(), Some("12 (FL 12.2)"));
        assert_eq!(directx_name(45_056).as_deref(), Some("12 (FL 11.0)"));
        assert_eq!(directx_name(0), None);
        assert_eq!(unix(116_444_736_000_000_000), 0);
        assert_eq!(unix(116_444_736_010_000_000), 1);
    }
}
