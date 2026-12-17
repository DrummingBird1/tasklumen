//! What the drivers of the graphics cards tell.

use super::Moment;
use crate::{
    model::{
        GpuKind, Sig, Ticks, Why,
        raw::{RawEngine, RawGpu, RawGpuMem, RawGpuProc, RawGpuProcMem, RawGpuSensors},
    },
    sim::world::{Process, World},
};

pub(super) fn gpus(world: &World, part: u64) -> Vec<RawGpu> {
    let cards = world.pc.graphics.iter().zip(&world.graphics);
    cards
        .map(|(card, now)| RawGpu {
            id: card.id,
            kind: card.kind,
            engines: now
                .engines
                .iter()
                .map(|engine| RawEngine {
                    kind: engine.kind,
                    running: if card.speaks {
                        Sig::Value(Ticks(engine.running.at(part)))
                    } else {
                        Sig::Unavailable(Why::NotSupported)
                    },
                })
                .collect(),
            memory: if card.kind == GpuKind::Npu {
                Sig::Unavailable(Why::NotSupported)
            } else {
                Sig::Value(RawGpuMem {
                    dedicated: now.dedicated,
                    dedicated_total: card.dedicated,
                    shared: now.shared,
                })
            },
        })
        .collect()
}

pub(super) fn gpu_processes(world: &World, at: Moment) -> Vec<RawGpuProc> {
    let mut rows = Vec::new();
    for process in &world.processes {
        for ((card, engine), running) in &process.engines {
            let here = &world.pc.graphics[*card];
            if here.speaks {
                rows.push(RawGpuProc {
                    pid: process.id.pid,
                    gpu: here.id,
                    engine: *engine as u32,
                    kind: world.graphics[*card].engines[*engine].kind,
                    running: Ticks(running.at(at.part())),
                    clock: Ticks(world.filetime(at.story_ms)),
                });
            }
        }
    }
    rows
}

pub(super) fn gpu_memory(world: &World) -> Vec<RawGpuProcMem> {
    let mut rows = Vec::new();
    for (card, now) in world.graphics.iter().enumerate() {
        if world.pc.graphics[card].kind == GpuKind::Npu {
            continue;
        }
        let uses = |process: &&Process| process.engines.iter().any(|(engine, _)| engine.0 == card);
        let users: Vec<&Process> = world.processes.iter().filter(uses).collect();
        let many = users.len().max(1) as u64;
        for process in users {
            // Most of it belongs to the one who fills it.
            let dedicated = match world.graphics_memory_of {
                Some(id) if id == process.id => now.dedicated * 9 / 10,
                Some(_) => now.dedicated / 10 / many,
                None => now.dedicated / many,
            };
            rows.push(RawGpuProcMem {
                pid: process.id.pid,
                gpu: world.pc.graphics[card].id,
                dedicated,
                shared: now.shared / many,
            });
        }
    }
    rows
}

pub(super) fn gpu_sensors(world: &World) -> Vec<RawGpuSensors> {
    let cards = world.pc.graphics.iter().zip(&world.graphics);
    cards
        .filter(|(card, _)| card.dedicated > 0)
        .map(|(card, now)| RawGpuSensors {
            id: card.id,
            temp: (now.heat * 10.0) as u32,
            fan_rpm: if now.heat < 52.0 {
                0
            } else {
                (600.0 + (now.heat - 52.0) * 70.0) as u32
            },
            power: (90.0 + 820.0 * now.load) as u32,
        })
        .collect()
}
