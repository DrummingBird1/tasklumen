//! Numbers that no PC should ever deliver.

use super::super::*;
use crate::model::{raw::*, *};

/// Any numbers, one after the other. After the last one, all are 0.
#[derive(Debug)]
pub(super) struct Noise {
    numbers: Vec<u64>,
    next: usize,
}

impl Noise {
    pub(super) fn new(numbers: Vec<u64>) -> Self {
        Self { numbers, next: 0 }
    }

    pub(super) fn number(&mut self) -> u64 {
        let number = self.numbers.get(self.next).copied();
        self.next += 1;
        number.unwrap_or(0)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.number() % limit
    }

    fn flag(&mut self) -> bool {
        self.below(2) == 1
    }

    fn small(&mut self) -> u32 {
        self.number() as u32
    }

    /// Also infinite, negative, and not a number at all.
    fn float(&mut self) -> f32 {
        f32::from_bits(self.small())
    }

    fn ticks(&mut self) -> Ticks {
        Ticks(self.number())
    }

    fn one_of<T: Copy, const N: usize>(&mut self, from: [T; N]) -> T {
        from[self.below(N as u64) as usize]
    }

    fn list<T>(&mut self, one: impl Fn(&mut Self) -> T) -> Vec<T> {
        (0..self.below(6)).map(|_| one(self)).collect()
    }

    fn sig<T>(&mut self, value: impl FnOnce(&mut Self) -> T) -> Sig<T> {
        match self.below(5) {
            0 => Sig::Unavailable(Why::NotSampledYet),
            1 => Sig::Unavailable(Why::AccessDenied),
            _ => Sig::Value(value(self)),
        }
    }

    fn reading<T>(&mut self, now: u64, data: impl FnOnce(&mut Self) -> T) -> Reading<T> {
        let at = match self.below(8) {
            0 => self.number(),
            1 => now.saturating_sub(30),
            2 => now.saturating_add(30),
            _ => now,
        };
        Reading {
            at: Mono(at),
            data: self.sig(data).into_result(),
        }
    }

    fn new_reading<T>(&mut self, now: u64, data: impl FnOnce(&mut Self) -> T) -> New<T> {
        (self.below(5) > 0).then(|| self.reading(now, data))
    }

    pub(super) fn tick(&mut self, now: u64) -> RawTick {
        RawTick {
            filetime: self.number(),
            cpu: self.new_reading(now, |it| RawCpu {
                per_lp: it.list(Self::processor),
            }),
            mem: self.new_reading(now, Self::memory),
            procs: self.new_reading(now, |it| Arc::new(it.procs())),
            disk_counters: self.new_reading(now, Self::flag),
            disk_list: self.new_reading(now, |it| it.list(Self::disk)),
            disks: self.list(|it| (it.disk().id, it.reading(now, Self::disk_counters))),
            disk_temps: self.new_reading(now, |it| {
                it.list(|it| (it.disk().id, it.sig(|it| DeciC(it.small() as i16))))
            }),
            volumes: self.new_reading(now, |it| it.list(Self::volume)),
            space: self.new_reading(now, |it| it.list(Self::space)),
            nics: self.new_reading(now, |it| it.list(Self::adapter)),
            tcp: self.new_reading(now, |it| RawTcp {
                v4: it.segments(),
                v6: it.segments(),
            }),
            gpus: self.new_reading(now, |it| it.list(Self::card)),
            gpu_sensors: self.new_reading(now, |it| it.list(Self::sensors)),
            gpu_procs: self.new_reading(now, |it| it.list(Self::card_proc)),
            gpu_proc_mem: self.new_reading(now, |it| it.list(Self::card_memory)),
            processor_power: self.new_reading(now, |it| it.list(Self::speed)),
            thermal_zones: self.new_reading(now, |it| it.list(Self::zone)),
            page_counters: self.new_reading(now, |it| RawPageCounters {
                utility: it.sig(Self::float),
                performance: it.sig(Self::float),
                memory: Sig::Unavailable(Why::NotSupported),
            }),
            windows: self.new_reading(now, |it| RawWindows {
                tops: it.list(Self::window),
                hung: it.list(Self::hung),
            }),
            front: self.new_reading(now, |it| RawFront {
                pid: Some(it.pid()),
                below: None,
            }),
            services: self.new_reading(now, |it| it.list(Self::service)),
            ports: self.new_reading(now, |it| it.list(Self::port)),
            identities: self.list(|it| (it.id(), Arc::new(it.identity()))),
            extra: self.new_reading(now, |it| RawExtra {
                procs: it.list(Self::extra),
                lost_events: it.small(),
            }),
            service: self.flag().then_some(ServiceLink::Connected),
            ..Default::default()
        }
    }

    fn pid(&mut self) -> u32 {
        self.below(6) as u32
    }

    fn id(&mut self) -> ProcId {
        let start = match self.below(4) {
            0 => self.number(),
            start => start,
        };
        ProcId {
            pid: self.pid(),
            start,
        }
    }

    fn name(&mut self) -> Arc<str> {
        self.one_of(["", "fox.exe", "svchost.exe", "vmmem", "Ä"])
            .into()
    }

    fn path(&mut self) -> Arc<str> {
        self.one_of([
            "",
            r"\",
            r"C:\fox.exe",
            r"C:\Fox\fox.exe",
            r"C:\Windows\a.exe",
        ])
        .into()
    }

    fn procs(&mut self) -> RawProcs {
        RawProcs {
            rows: self.list(Self::proc),
            idle_cycles: self.number(),
            last_number: self.flag().then(|| self.number()),
            threads_since: self.flag().then(|| Mono(self.number())),
        }
    }

    fn proc(&mut self) -> RawProc {
        RawProc {
            id: self.id(),
            parent_pid: self.pid(),
            name: self.name(),
            class: self.one_of([
                ProcClass::Program,
                ProcClass::Program,
                ProcClass::System,
                ProcClass::MemoryCompression,
            ]),
            session: self.pid(),
            base_priority: self.number() as i8,
            threads: self.small(),
            handles: self.small(),
            cycles: self.number(),
            user: self.ticks(),
            kernel: self.ticks(),
            busiest_thread: self.flag().then(|| self.ticks()),
            suspended: self.flag(),
            ws: self.number(),
            ws_private: self.number(),
            ws_peak: self.number(),
            commit: self.number(),
            paged_pool: self.number(),
            nonpaged_pool: self.number(),
            faults: self.small(),
            hard_faults: self.small(),
            io: IoTotals {
                read_ops: self.number(),
                write_ops: self.number(),
                other_ops: self.number(),
                read: self.number(),
                write: self.number(),
                other: self.number(),
            },
            disk: self.sig(Self::transfer),
            job: Sig::Value(0),
        }
    }

    fn identity(&mut self) -> Identity {
        Identity {
            path: self.flag().then(|| self.path()),
            package: self.sig(|it| {
                it.flag().then(|| Package {
                    family: it.name(),
                    display_name: None,
                })
            }),
            app_id: self.sig(|it| it.flag().then(|| it.name())),
            same_user: self.sig(Self::flag),
            elevated: self.sig(Self::flag),
            critical: self.sig(Self::flag),
            core: self.flag(),
            company: self.flag().then(|| self.name()),
            description: self.flag().then(|| self.name()),
        }
    }

    fn processor(&mut self) -> RawLp {
        RawLp {
            idle: self.ticks(),
            kernel: self.ticks(),
            user: self.ticks(),
            dpc: self.ticks(),
            interrupt: self.ticks(),
        }
    }

    fn memory(&mut self) -> RawMem {
        RawMem {
            total: self.number(),
            available: self.number(),
            commit: self.sig(Self::number),
            commit_limit: self.sig(Self::number),
            paged_pool: self.sig(Self::number),
            nonpaged_pool: self.sig(Self::number),
            paging: self.sig(|it| RawPaging {
                read_ops: it.small(),
                pages_read: it.small(),
                pages_written: it.small(),
            }),
        }
    }

    fn transfer(&mut self) -> RawTransfer {
        RawTransfer {
            read: self.number(),
            write: self.number(),
        }
    }

    fn disk(&mut self) -> RawDisk {
        RawDisk {
            id: DiskId {
                number: self.below(3) as u32,
                generation: self.below(2) as u32,
            },
            media: Media::Unknown,
            fixed: self.flag(),
        }
    }

    fn disk_counters(&mut self) -> RawDiskCounters {
        RawDiskCounters {
            bytes: self.transfer(),
            read_ops: self.small(),
            write_ops: self.small(),
            read_time: self.ticks(),
            write_time: self.ticks(),
            idle_time: self.ticks(),
            query_time: self.ticks(),
            queue: self.small(),
        }
    }

    fn volume(&mut self) -> RawVolume {
        RawVolume {
            letter: self.one_of(['C', 'D']),
            disks: self.list(|it| it.disk().id),
            windows: self.flag(),
            pagefile: self.flag(),
        }
    }

    fn space(&mut self) -> RawSpace {
        RawSpace {
            letter: self.one_of(['C', 'D']),
            free: self.sig(Self::number),
            total: self.sig(Self::number),
        }
    }

    fn adapter(&mut self) -> RawNic {
        RawNic {
            id: NicId(self.below(3)),
            rx: self.number(),
            tx: self.number(),
            link: self.sig(|it| LinkSpeed {
                rx: it.number(),
                tx: it.number(),
            }),
        }
    }

    fn segments(&mut self) -> RawSegments {
        RawSegments {
            sent: self.number(),
            resent: self.small(),
        }
    }

    fn engine(&mut self) -> EngineKind {
        self.one_of([EngineKind::Graphics, EngineKind::Copy, EngineKind::Other])
    }

    fn card(&mut self) -> RawGpu {
        RawGpu {
            id: GpuId(self.below(2)),
            kind: GpuKind::Gpu,
            engines: self.list(|it| RawEngine {
                kind: it.engine(),
                running: it.sig(Self::ticks),
            }),
            memory: self.sig(|it| RawGpuMem {
                dedicated: it.number(),
                dedicated_total: it.number(),
                shared: it.number(),
            }),
        }
    }

    fn sensors(&mut self) -> RawGpuSensors {
        RawGpuSensors {
            id: GpuId(self.below(2)),
            temp: self.small(),
            fan_rpm: self.small(),
            power: self.small(),
        }
    }

    fn card_proc(&mut self) -> RawGpuProc {
        RawGpuProc {
            pid: self.pid(),
            gpu: GpuId(self.below(2)),
            engine: self.below(2) as u32,
            kind: self.engine(),
            running: self.ticks(),
            clock: self.ticks(),
        }
    }

    fn card_memory(&mut self) -> RawGpuProcMem {
        RawGpuProcMem {
            pid: self.pid(),
            gpu: GpuId(self.below(2)),
            dedicated: self.number(),
            shared: self.number(),
        }
    }

    fn speed(&mut self) -> RawProcessorPower {
        RawProcessorPower {
            max_mhz: self.small(),
            limit_mhz: self.small(),
            current_mhz: self.small(),
        }
    }

    fn zone(&mut self) -> RawThermalZone {
        RawThermalZone {
            name: self.name(),
            limit_percent: self.sig(Self::small),
            reason: self.sig(Self::small),
            temp: self.sig(Self::small),
        }
    }

    fn window(&mut self) -> RawTopWindow {
        RawTopWindow {
            hwnd: self.below(4) as isize,
            pid: self.pid(),
            title: self.name(),
            flags: WindowFlags::default(),
            app_id: self.flag().then(|| self.name()),
        }
    }

    fn hung(&mut self) -> RawHungWindow {
        RawHungWindow {
            hwnd: self.below(4) as isize,
            pid: self.pid(),
            debugged: self.sig(Self::flag),
            minimized: self.flag(),
        }
    }

    fn service(&mut self) -> RawService {
        RawService {
            name: self.name(),
            display_name: self.name(),
            state: ServiceState::Running,
            pid: self.pid(),
            shared: self.flag(),
            per_user: self.flag(),
            start: Sig::Unavailable(Why::AccessDenied),
            host_group: self.sig(Self::name),
            description: self.sig(Self::name),
        }
    }

    fn port(&mut self) -> RawPort {
        RawPort {
            proto: Proto::Tcp,
            local: ([0, 0, 0, 0], self.number() as u16).into(),
            remote: None,
            state: None,
            pid: self.pid(),
            opened: self.flag().then(|| self.number()),
            service: self.flag().then(|| self.name()),
        }
    }

    fn extra(&mut self) -> RawExtraProc {
        let [net_rx, net_tx, disk_read, disk_write] =
            [(); 4].map(|()| self.flag().then(|| self.number()));
        RawExtraProc {
            id: self.id(),
            net_rx,
            net_tx,
            disk_read,
            disk_write,
        }
    }
}
