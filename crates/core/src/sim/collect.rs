//! Reads the simulated PC, as the collectors of the probe read a real one.

mod graphics;
mod hide;
mod people;
mod ports;
mod tables;

pub(super) use people::{columns, identity};
pub(super) use ports::ports;
pub(super) use tables::{service_rows, services};

use super::{
    noise::Noise,
    pc::{self, MIB},
    world::{Process, World},
};
use crate::model::{
    Collector, CollectorCost, CollectorState, Consumer, DeciC, Demand, IoTotals, LinkSpeed,
    MemParts, Mono, PowerMode, PowerSource, ProcId, Row, ServiceLink, Sig, Surface, SysEvent,
    Ticks, Why,
    raw::{
        New, RawCpu, RawDisk, RawDiskCounters, RawExtra, RawExtraProc, RawFront, RawLp, RawMem,
        RawNic, RawPageCounters, RawPaging, RawProc, RawProcessorPower, RawProcs, RawSegments,
        RawSpace, RawTcp, RawThermalZone, RawTick, RawTransfer, RawVolume, Reading,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// The moment of a reading: the time of the PC, and the milliseconds of the story.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment {
    pub(super) now: Mono,
    pub(super) story_ms: u64,
}

impl Moment {
    /// The milliseconds since the last full second.
    fn part(self) -> u64 {
        self.story_ms % 1000
    }

    fn reading<T>(self, data: T) -> New<T> {
        Some(Reading {
            at: self.now,
            data: Ok(data),
        })
    }
}

/// What Windows reports by itself when it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reported {
    mode: PowerMode,
    online: bool,
    restart_pending: bool,
}

/// What has to be remembered from one reading to the next.
#[derive(Debug, Default)]
pub(super) struct Reader {
    /// The time of the busiest thread of every process at the last list.
    threads: HashMap<ProcId, u64>,
    threads_since: Option<Mono>,
    /// Processes that were looked at.
    known: HashSet<ProcId>,
    reported: Option<Reported>,
    /// Seconds of the story whose reports were passed on.
    reports_read: u64,
}

impl Reader {
    /// What is read once.
    pub(super) fn read_once(&mut self, world: &World, at: Moment, tick: &mut RawTick) {
        let disk = |disk: &pc::Disk| RawDisk {
            id: disk.id,
            media: disk.media,
            fixed: !disk.removable,
        };
        let volumes = world.pc.disks.iter().flat_map(|disk| {
            disk.drives.iter().map(|drive| RawVolume {
                letter: drive.letter,
                disks: vec![disk.id],
                windows: drive.letter == 'C',
                pagefile: drive.letter == 'C',
            })
        });
        tick.disk_list = at.reading(world.pc.disks.iter().map(disk).collect());
        tick.volumes = at.reading(volumes.collect());
    }

    /// What can wait until the first numbers are on the screen.
    pub(super) fn read_when_settled(&mut self, world: &World, at: Moment, tick: &mut RawTick) {
        tick.disk_counters = at.reading(true);
        tick.signin = at.reading(world.signed_in);
        tick.security = at.reading(tables::security());
        tick.event_sources = tables::event_sources();
        tick.service = Some(if world.pc.service {
            ServiceLink::Connected
        } else {
            ServiceLink::NotInstalled
        });
    }

    /// What Windows reports without being asked. Nothing, if nothing has changed.
    pub(super) fn read_reports(&mut self, world: &World, at: Moment, tick: &mut RawTick) {
        let now = Reported {
            mode: world.power_mode(),
            online: !world.now.offline,
            restart_pending: world.now.restart_pending,
        };
        let before = self.reported.replace(now);
        if before.is_none_or(|before| before.mode != now.mode) {
            tick.power_mode = at.reading(now.mode);
        }
        if before.is_none_or(|before| before.online != now.online) {
            tick.route = at.reading(now.online.then_some(pc::NIC));
            tick.online = at.reading(now.online);
            tick.metered = at.reading(false);
        }
        if before.is_none_or(|before| before.restart_pending != now.restart_pending) {
            tick.restart_pending = at.reading(now.restart_pending);
        }
        let until = at.story_ms / 1000 + 1;
        tick.events = world.reports(self.reports_read..until);
        self.reports_read = until;
        // Somebody looks at every process once, soon after it has started.
        for process in &world.processes {
            if self.known.insert(process.id) {
                tick.identities
                    .push((process.id, Arc::new(identity(process))));
            }
        }
    }

    /// Everything that belongs to this row of the timetable.
    pub(super) fn read(
        &mut self,
        row: Row,
        world: &World,
        at: Moment,
        demands: &[(Consumer, Demand)],
        tick: &mut RawTick,
    ) {
        let part = at.part();
        match row {
            Row::Fast => {
                tick.cpu = at.reading(cpu(world, part));
                tick.mem = at.reading(mem(world, part));
                let disks = world.pc.disks.iter().zip(&world.disks);
                tick.disks = disks
                    .filter_map(|(disk, now)| {
                        Some((disk.id, at.reading(disk_counters(now, part))?))
                    })
                    .collect();
            }
            Row::Sweep => tick.procs = at.reading(Arc::new(self.processes(world, at))),
            Row::Windows => {
                tick.windows = at.reading(tables::windows(world));
                tick.front = at.reading(front(world));
            }
            Row::Net => {
                tick.nics = at.reading(vec![RawNic {
                    id: pc::NIC,
                    rx: world.wire.0.at(part),
                    tx: world.wire.1.at(part),
                    link: Sig::Value(LinkSpeed {
                        rx: world.pc.link.0,
                        tx: world.pc.link.1,
                    }),
                }]);
                tick.tcp = at.reading(tcp(world, part));
            }
            Row::Gpu => tick.gpus = at.reading(graphics::gpus(world, part)),
            Row::GpuProcess => tick.gpu_procs = at.reading(graphics::gpu_processes(world, at)),
            Row::GpuProcessMemory => tick.gpu_proc_mem = at.reading(graphics::gpu_memory(world)),
            Row::GpuSensors => tick.gpu_sensors = at.reading(graphics::gpu_sensors(world)),
            Row::Limit => {
                let limit = world.now.limit.map_or(1.0, |(limit, _)| limit);
                let mhz = f64::from(world.pc.mhz);
                let one = RawProcessorPower {
                    max_mhz: world.pc.mhz,
                    limit_mhz: (mhz * limit) as u32,
                    current_mhz: (mhz * world.pace.min(1.0)) as u32,
                };
                tick.processor_power = at.reading(vec![one; world.pc.logical as usize]);
                tick.thermal_zones = at.reading(thermal_zones(world));
            }
            Row::Space => tick.space = at.reading(space(world)),
            Row::PagePdh => {
                tick.page_counters = at.reading(RawPageCounters {
                    utility: Sig::Value((world.load * world.pace * 100.0) as f32),
                    performance: Sig::Value((world.pace * 100.0) as f32),
                    memory: Sig::Value(MemParts {
                        standby: world.memory.standby,
                        modified: world.memory.modified,
                        free: world.memory.free,
                    }),
                });
            }
            Row::Service if world.pc.service => tick.extra = at.reading(extra(world, part)),
            Row::Service => {}
            Row::Columns => {
                let visible =
                    |(_, demand): &&(Consumer, Demand)| demand.surface == Surface::Visible;
                for id in demands
                    .iter()
                    .filter(visible)
                    .flat_map(|(_, demand)| &demand.rows)
                {
                    let process = world.processes.iter().find(|process| process.id == *id);
                    if let Some(process) = process {
                        tick.columns
                            .push((*id, Arc::new(columns(world, process, at.now))));
                    }
                }
            }
            Row::Ports => tick.ports = at.reading(ports(world)),
            Row::DiskTemp => {
                let disks = world.pc.disks.iter().zip(&world.disks);
                tick.disk_temps = at.reading(
                    disks
                        .map(|(disk, now)| {
                            // Memory sticks have nothing that measures it.
                            let temp = if disk.removable {
                                Sig::Unavailable(Why::NotSupported)
                            } else {
                                Sig::Value(DeciC((now.heat * 10.0) as i16))
                            };
                            (disk.id, temp)
                        })
                        .collect(),
                );
            }
            Row::Sessions => tick.sessions = at.reading(tables::sessions(world, at)),
            Row::Minute => {
                tick.services = at.reading(services(world));
                tick.power_source = at.reading(PowerSource {
                    on_ac: world.pc.plugged_in,
                    battery: world
                        .pc
                        .battery
                        .map(|_| crate::model::Ratio::of(world.charge, 1.0)),
                });
            }
            Row::RestartPending => tick.restart_pending = at.reading(world.now.restart_pending),
            Row::Push | Row::Once => {}
        }
        tick.health.extend(costs(row, world, at));
    }

    /// What the PC hides stays hidden.
    pub(super) fn hide(&self, world: &World, tick: &mut RawTick) {
        for signal in &world.now.hidden {
            hide::hide(*signal, tick);
        }
    }

    fn processes(&mut self, world: &World, at: Moment) -> RawProcs {
        let part = at.part();
        let threads: HashMap<ProcId, u64> = world
            .processes
            .iter()
            .map(|process| (process.id, process.thread.at(part)))
            .collect();
        let since = self.threads_since.replace(at.now);
        let rows = world.processes.iter().map(|process| {
            let used = threads[&process.id];
            let before = self.threads.get(&process.id).copied().unwrap_or_default();
            RawProc {
                busiest_thread: since.map(|_| Ticks(used - before)),
                ..raw_process(process, part)
            }
        });
        let procs = RawProcs {
            rows: rows.collect(),
            idle_cycles: world.idle_cycles.at(part),
            last_number: Some(world.started),
            threads_since: since,
        };
        self.threads = threads;
        procs
    }
}

fn raw_process(process: &Process, part: u64) -> RawProc {
    let handles = u64::from(process.handles);
    let threads = u64::from(process.threads);
    RawProc {
        id: process.id,
        parent_pid: process.parent,
        name: process.card.file.clone(),
        class: process.class,
        session: process.session,
        base_priority: process.priority(),
        threads: process.threads,
        handles: process.handles,
        cycles: process.cycles.at(part),
        user: Ticks(process.user.at(part)),
        kernel: Ticks(process.kernel.at(part)),
        busiest_thread: None,
        suspended: process.suspended,
        ws: process.private + process.shared,
        ws_private: process.private,
        ws_peak: process.peak,
        commit: process.commit,
        paged_pool: 60_000 + handles * 260,
        nonpaged_pool: 6_000 + handles * 70 + threads * 800,
        faults: process.faults.at(part) as u32,
        hard_faults: process.hard_faults.at(part) as u32,
        io: IoTotals {
            read_ops: process.reads.at(part),
            write_ops: process.writes.at(part),
            other_ops: process.others.at(part),
            read: process.read.at(part),
            write: process.written.at(part),
            other: process.others.at(part) * 90,
        },
        disk: Sig::Value(RawTransfer {
            read: process.disk_read.at(part),
            write: process.disk_written.at(part),
        }),
        job: Sig::Value(if process.card.package.is_some() {
            process.id.pid / 4
        } else {
            0
        }),
    }
}

fn cpu(world: &World, part: u64) -> RawCpu {
    let lps = world.lps.iter().map(|lp| RawLp {
        idle: Ticks(lp.idle.at(part)),
        kernel: Ticks(lp.kernel.at(part)),
        user: Ticks(lp.user.at(part)),
        dpc: Ticks(lp.dpc.at(part)),
        interrupt: Ticks(lp.interrupt.at(part)),
    });
    RawCpu {
        per_lp: lps.collect(),
    }
}

fn mem(world: &World, part: u64) -> RawMem {
    let memory = &world.memory;
    RawMem {
        total: world.pc.memory,
        available: memory.available,
        commit: Sig::Value(memory.promised),
        commit_limit: Sig::Value(memory.limit),
        paged_pool: Sig::Value(memory.paged_pool),
        nonpaged_pool: Sig::Value(memory.nonpaged_pool),
        paging: Sig::Value(RawPaging {
            read_ops: memory.page_reads.at(part) as u32,
            pages_read: memory.pages_read.at(part) as u32,
            pages_written: memory.pages_written.at(part) as u32,
        }),
    }
}

fn disk_counters(disk: &super::world::DiskNow, part: u64) -> RawDiskCounters {
    RawDiskCounters {
        bytes: RawTransfer {
            read: disk.read.at(part),
            write: disk.written.at(part),
        },
        read_ops: disk.reads.at(part) as u32,
        write_ops: disk.writes.at(part) as u32,
        read_time: Ticks(disk.read_time(part)),
        write_time: Ticks(disk.write_time(part)),
        idle_time: Ticks(disk.idle.at(part)),
        query_time: Ticks(disk.clock.at(part)),
        queue: disk.queue,
    }
}

fn tcp(world: &World, part: u64) -> RawTcp {
    let (sent, again) = (world.segments.0.at(part), world.segments.1.at(part));
    let newer = RawSegments {
        sent: sent / 4,
        resent: (again / 4) as u32,
    };
    RawTcp {
        v4: RawSegments {
            sent: sent - newer.sent,
            resent: again as u32 - newer.resent,
        },
        v6: newer,
    }
}

fn front(world: &World) -> RawFront {
    let owner = |unit: usize| {
        let mut processes = world.processes.iter();
        processes
            .find(|process| process.unit == unit)
            .map(|process| process.id.pid)
    };
    let front = world.now.front.and_then(owner);
    let own = world.tasklumen().map(|id| id.pid);
    if world.pc.tasklumen_in_front && own.is_some() {
        RawFront {
            pid: own,
            below: front,
        }
    } else {
        RawFront {
            pid: front,
            below: None,
        }
    }
}

fn thermal_zones(world: &World) -> Vec<RawThermalZone> {
    let (limit, reason) = world.now.limit.unwrap_or((1.0, 0));
    let zone = |(place, name): (usize, &&'static str)| RawThermalZone {
        name: (*name).into(),
        limit_percent: Sig::Value((limit * 100.0 + 0.5) as u32),
        reason: Sig::Value(reason),
        // The second one is the case, which stays cooler.
        temp: Sig::Value(((world.heat - 14.0 * place as f64 + 273.15) * 10.0) as u32),
    };
    world.pc.zones.iter().enumerate().map(zone).collect()
}

fn space(world: &World) -> Vec<RawSpace> {
    let drives = world.pc.disks.iter().flat_map(|disk| &disk.drives);
    drives
        .map(|drive| {
            let told = world
                .now
                .space
                .iter()
                .rev()
                .find(|(letter, _)| *letter == drive.letter);
            // Files come and go all the time.
            let noise = world
                .noise()
                .named("files")
                .of(u64::from(u32::from(drive.letter)));
            let mood = (noise.drift(world.second() / 30, 20) * 60.0) as u64 * MIB;
            let free = told.map_or(drive.free.saturating_sub(mood), |(_, free)| *free);
            RawSpace {
                letter: drive.letter,
                free: Sig::Value(free),
                total: Sig::Value(drive.total),
            }
        })
        .collect()
}

fn extra(world: &World, part: u64) -> RawExtra {
    let procs = world.processes.iter().map(|process| RawExtraProc {
        id: process.id,
        net_rx: Some(process.received.at(part)),
        net_tx: Some(process.sent.at(part)),
        disk_read: Some(process.disk_read.at(part)),
        disk_write: Some(process.disk_written.at(part)),
    });
    RawExtra {
        procs: procs.collect(),
        lost_events: 0,
    }
}

/// What the collectors of this row would need on a real PC.
fn costs(row: Row, world: &World, at: Moment) -> Vec<CollectorCost> {
    let noise: Noise = world.noise().named("cost").of(row as u64);
    let cost = |collector: Collector, usual: f64, place: u64| CollectorCost {
        collector,
        device: None,
        cost_ms: Sig::Value((usual * noise.of(place).between(at.story_ms, 0.8, 1.3)) as f32),
        stretched: 1,
        state: CollectorState::Working,
        error: None,
    };
    let one = |collector, usual| vec![cost(collector, usual, 0)];
    match row {
        Row::Fast => {
            let mut all = vec![
                cost(Collector::Cpu, 0.04, 0),
                cost(Collector::Memory, 0.02, 1),
            ];
            all.extend(world.pc.disks.iter().map(|disk| CollectorCost {
                device: Some(disk.id.number.into()),
                ..cost(Collector::Disks, 0.06, 2 + u64::from(disk.id.number))
            }));
            all
        }
        Row::Sweep => one(Collector::Processes, 0.006 * world.processes.len() as f64),
        Row::Windows => one(Collector::Windows, 0.35),
        Row::Net => one(Collector::Network, 0.09),
        Row::Gpu => one(Collector::Gpu, 0.12),
        Row::GpuProcess => one(Collector::GpuProcesses, 1.9),
        Row::Limit => one(Collector::Limits, 0.11),
        Row::Space => one(Collector::Volumes, 0.05),
        Row::PagePdh => one(Collector::PageCounters, 0.31),
        Row::Columns => one(Collector::Columns, 0.8),
        Row::Ports => one(Collector::Ports, 0.22),
        Row::GpuSensors => one(Collector::GpuSensors, 0.05),
        Row::DiskTemp => one(Collector::DiskSensors, 0.4),
        Row::Sessions => one(Collector::Sessions, 0.15),
        Row::Minute => one(Collector::Services, 2.4),
        Row::RestartPending => one(Collector::UpdateState, 0.2),
        _ => Vec::new(),
    }
}

impl World {
    /// Reports of Windows from these seconds of the story. The first one also has what was reported
    /// before the story began.
    fn reports(&self, seconds: std::ops::Range<u64>) -> Vec<SysEvent> {
        let mut events: Vec<SysEvent> = self
            .reports_in(seconds)
            .map(|(second, seconds_ago, report)| SysEvent {
                signal: report.signal,
                event_id: report.event_id,
                at: self.time_of(second, seconds_ago),
                unix_s: self.calendar_at(second) - seconds_ago as i64,
                link: (report.what != 0).then(|| {
                    let name = Noise::new(report.what);
                    u128::from(name.number(0)) << 64 | u128::from(name.number(1))
                }),
            })
            .collect();
        events.sort_by_key(|event| event.unix_s);
        events
    }
}
