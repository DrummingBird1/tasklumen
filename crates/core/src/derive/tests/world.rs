//! A PC on which everything goes on at a constant speed. So every rate is known, however early or
//! late it is read, and whoever shows another number has made a mistake.

mod devices;

use super::{super::*, identity};
use crate::model::{raw::*, *};
use devices::{card, cpu, disk, disk_counters, memory, nic, raw_disk, space, tcp, volume};
use std::time::Duration;

/// 100 ns units in a millisecond.
const MS: u64 = 10_000;
/// The calendar clock when Windows started.
const BOOT: u64 = 1_000_000 * MS;
const LPS: usize = 4;
/// What all processors together have in a millisecond, and for how much of it they work.
const WHOLE: u64 = LPS as u64 * MS;
pub(super) const BUSY: u64 = WHOLE / 2;

const CARD: GpuId = GpuId(7);
const NAMES: [&str; 3] = ["one.exe", "two.exe", "three.exe"];

/// A process. All times are milliseconds in which the PC was awake.
#[derive(Clone, Debug)]
pub(super) struct Life {
    pub(super) pid: u32,
    /// The number of the process that started it.
    pub(super) parent: u32,
    pub(super) start: u64,
    pub(super) end: u64,
    /// What it does in each millisecond: ticks of work, and bytes.
    pub(super) work: u64,
    pub(super) bytes: u64,
}

/// One call of the deriver.
#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub(super) wait: u64,
    /// Hours of sleep before it.
    pub(super) sleep: Option<u64>,
    /// A bit for each source: whether it is read, whether it fails.
    pub(super) reads: u32,
    pub(super) fails: u32,
    /// How long each source takes to answer.
    pub(super) delays: u64,
}

impl Step {
    /// Everything is read in time.
    pub(super) const PUNCTUAL: Self = Self {
        wait: 1000,
        sleep: None,
        reads: u32::MAX,
        fails: 0,
        delays: 0,
    };
}

#[derive(Clone, Copy)]
enum Source {
    Cpu,
    Memory,
    Procs,
    Disks,
    Drives,
    Adapters,
    Tcp,
    Cards,
    CardProcs,
    CardMemory,
    Extra,
    Windows,
    Front,
    Names,
    Services,
    Ports,
}

const SOURCES: usize = Source::Ports as usize + 1;

pub(super) struct World {
    lives: Vec<Life>,
    /// The time awake, and when it slept for how long.
    now: u64,
    naps: Vec<(u64, u64)>,
    /// When each source answered last.
    read: [u64; SOURCES],
    /// The time of the list with which the next one is compared, and of the newest one.
    compared: Option<u64>,
    list: Option<u64>,
    /// How many values were shown, all of them right, and how many were missing.
    pub(super) right: usize,
    pub(super) missing: usize,
}

impl World {
    pub(super) fn new(lives: Vec<Life>) -> Self {
        Self {
            lives,
            now: 100_000,
            naps: Vec::new(),
            read: [0; SOURCES],
            compared: None,
            list: None,
            right: 0,
            missing: 0,
        }
    }

    pub(super) fn facts() -> Facts {
        Facts {
            own: ProcId { pid: 1, start: 1 },
            session: 1,
            system_root: r"C:\Windows".into(),
            shared_folders: Vec::new(),
        }
    }

    pub(super) fn table() -> Timetable {
        let mut table = Timetable::idle(Mono(0));
        for row in Row::ALL {
            table.set(Mono(0), *row, Pace::Every(Duration::from_secs(1)));
        }
        table
    }

    /// The same moment on the clock that goes on during sleep.
    fn mono(&self, awake: u64) -> Mono {
        let naps = self.naps.iter().filter(|(at, _)| *at < awake);
        Mono(awake + naps.map(|(_, length)| length).sum::<u64>())
    }

    fn filetime(&self, awake: u64) -> u64 {
        BOOT + self.mono(awake).0 * MS
    }

    fn id(&self, life: &Life) -> ProcId {
        ProcId {
            pid: life.pid,
            start: self.filetime(life.start),
        }
    }

    fn alive(&self, at: u64) -> impl Iterator<Item = (usize, &Life)> {
        let lives = self.lives.iter().enumerate();
        lives.filter(move |(_, life)| life.start <= at && at < life.end)
    }

    pub(super) fn slept(&mut self, hours: u64) -> Mono {
        let last = self.read.into_iter().fold(self.now, u64::max);
        self.naps.push((last, hours * 3_600_000));
        self.compared = None;
        self.list = None;
        self.now = last + 1;
        self.now()
    }

    pub(super) fn now(&self) -> Mono {
        self.mono(self.now)
    }

    /// What comes in with this step.
    pub(super) fn read(&mut self, step: Step) -> RawTick {
        self.now += step.wait;
        let mut at = [None; SOURCES];
        for (place, at) in at.iter_mut().enumerate() {
            if step.reads >> place & 1 == 1 {
                let delay = (step.delays >> (3 * place) & 7) * 7;
                let last = &mut self.read[place];
                *last = (*last).max(self.now + delay);
                *at = Some((*last, step.fails >> place & 1 == 1));
            }
        }
        if let Some((at, false)) = at[Source::Procs as usize]
            && self.list < Some(at)
        {
            self.compared = self.list.replace(at);
        }
        let this = &*self;
        macro_rules! reading {
            ($source:ident, $make:expr) => {
                at[Source::$source as usize].map(|(at, fails)| Reading {
                    at: this.mono(at),
                    data: if fails {
                        Err(Why::AccessDenied)
                    } else {
                        Ok($make(at))
                    },
                })
            };
        }
        let disks = (0..2).filter_map(|number| {
            let counters = |at| disk_counters(at, number);
            Some((disk(number), reading!(Disks, counters)?))
        });
        let names = at[Source::Names as usize];
        let names = names.map_or(Vec::new(), |(at, _)| this.identities(at));
        RawTick {
            filetime: this.filetime(this.now),
            cpu: reading!(Cpu, cpu),
            mem: reading!(Memory, memory),
            procs: reading!(Procs, |at| Arc::new(this.procs(at))),
            disk_counters: reading!(Procs, |_| true),
            disk_list: reading!(Drives, |_| vec![raw_disk(0), raw_disk(1)]),
            disks: disks.collect(),
            volumes: reading!(Drives, |_| vec![volume('D', 1), volume('C', 0)]),
            space: reading!(Drives, |_| vec![space('C'), space('D')]),
            nics: reading!(Adapters, |at| vec![nic(at, 2), nic(at, 1)]),
            tcp: reading!(Tcp, tcp),
            gpus: reading!(Cards, |at| vec![card(at)]),
            gpu_procs: reading!(CardProcs, |at| this.card_procs(at)),
            gpu_proc_mem: reading!(CardMemory, |at| this.card_memory(at)),
            extra: reading!(Extra, |at| this.extra(at)),
            service: Some(ServiceLink::Connected),
            windows: reading!(Windows, |at| this.windows(at)),
            front: reading!(Front, |at| this.front(at)),
            identities: names,
            services: reading!(Services, |at| this.services(at)),
            ports: reading!(Ports, |at| this.ports(at)),
            ..Default::default()
        }
    }

    fn procs(&self, at: u64) -> RawProcs {
        let rows = self.alive(at).map(|(place, life)| {
            let age = at - life.start;
            let bytes = life.bytes * age;
            RawProc {
                name: NAMES[place % 3].into(),
                parent_pid: life.parent,
                user: Ticks(life.work * age),
                cycles: life.work * age * 3,
                base_priority: if place % 3 == 0 { 4 } else { 8 },
                hard_faults: bytes as u32,
                io: IoTotals {
                    read: bytes,
                    write: bytes * 2,
                    ..Default::default()
                },
                disk: Sig::Value(RawTransfer {
                    read: bytes,
                    write: bytes,
                }),
                ..processes::tests::raw_proc(self.id(life))
            }
        });
        RawProcs {
            rows: rows.collect(),
            ..Default::default()
        }
    }

    fn identities(&self, at: u64) -> Vec<(ProcId, Arc<Identity>)> {
        let named = |(place, life): (usize, &Life)| {
            let name = NAMES[place % 3];
            let path = format!(r"C:\Apps\{name}\{name}");
            (self.id(life), Arc::new(identity(Some(&path))))
        };
        self.alive(at).map(named).collect()
    }

    fn card_procs(&self, at: u64) -> Vec<RawGpuProc> {
        let row = |(_, life): (usize, &Life)| RawGpuProc {
            pid: life.pid,
            gpu: CARD,
            engine: 0,
            kind: EngineKind::Compute,
            running: Ticks(life.work * (at - life.start)),
            clock: Ticks(WHOLE * at),
        };
        self.alive(at).map(row).collect()
    }

    fn card_memory(&self, at: u64) -> Vec<RawGpuProcMem> {
        let row = |(_, life): (usize, &Life)| RawGpuProcMem {
            pid: life.pid,
            gpu: CARD,
            dedicated: life.bytes,
            shared: 0,
        };
        self.alive(at).map(row).collect()
    }

    fn extra(&self, at: u64) -> RawExtra {
        let row = |(_, life): (usize, &Life)| {
            let bytes = Some(life.bytes * (at - life.start));
            RawExtraProc {
                id: self.id(life),
                net_rx: bytes,
                net_tx: bytes,
                disk_read: None,
                disk_write: None,
            }
        };
        RawExtra {
            procs: self.alive(at).map(row).collect(),
            lost_events: 0,
        }
    }

    /// Everybody has a window that hangs. Its handle says whose it is.
    fn windows(&self, at: u64) -> RawWindows {
        let top = |(place, life): (usize, &Life)| RawTopWindow {
            hwnd: place as isize,
            pid: life.pid,
            title: "A window".into(),
            flags: WindowFlags::default(),
            app_id: None,
        };
        let hung = |(place, life): (usize, &Life)| RawHungWindow {
            hwnd: place as isize,
            pid: life.pid,
            debugged: Sig::Value(false),
            minimized: place % 2 == 0,
        };
        RawWindows {
            tops: self.alive(at).map(top).collect(),
            hung: self.alive(at).map(hung).collect(),
        }
    }

    fn front(&self, at: u64) -> RawFront {
        let running: Vec<_> = self.alive(at).collect();
        let front = running.get(at as usize / 1000 % (running.len() + 1));
        RawFront {
            pid: front.map(|(_, life)| life.pid),
            below: None,
        }
    }

    fn services(&self, at: u64) -> Vec<RawService> {
        let service = |(place, life): (usize, &Life)| RawService {
            name: format!("{place}").into(),
            display_name: "A service".into(),
            state: ServiceState::Running,
            pid: life.pid,
            shared: false,
            per_user: false,
            start: Sig::Value(ServiceStart::Manual),
            host_group: Sig::Unavailable(Why::NotSupported),
            description: Sig::Unavailable(Why::NotSupported),
        };
        let hosts = self.alive(at).filter(|(place, _)| place % 4 == 0);
        hosts.map(service).collect()
    }

    fn ports(&self, at: u64) -> Vec<RawPort> {
        let port = |(place, life): (usize, &Life)| RawPort {
            proto: Proto::Udp,
            local: ([127, 0, 0, 1], place as u16).into(),
            remote: None,
            state: None,
            pid: life.pid,
            opened: None,
            service: None,
        };
        self.alive(at).map(port).collect()
    }

    /// Compares everything that a snapshot shows with what really happens.
    pub(super) fn check(&mut self, snapshot: &Snapshot) {
        let mut seen = Seen::default();
        let busy = BUSY as f64 / WHOLE as f64;
        if let Some(cpu) = snapshot.cpu.get() {
            seen.ratio(cpu.total, busy);
            seen.ratio(cpu.kernel, busy / 2.);
            seen.ratio(cpu.interrupts, 1. / 100.);
            seen.ratio(cpu.interrupts_lp, 1. / 100.);
            for lp in cpu.per_lp.value().into_iter().flatten() {
                seen.ratio(Sig::Value(*lp), busy);
            }
        }
        if let Some(memory) = snapshot.mem.get() {
            seen.rate(memory.page_reads, 2000.);
            seen.rate(memory.pages, 10_000.);
        }
        for disk in snapshot.disks.get().into_iter().flatten() {
            let times = f64::from(disk.id.number + 1);
            seen.ratio(disk.active, 0.25);
            seen.rate(disk.latency, 0.5 / times);
            seen.rate(disk.read, 7_000_000.);
            seen.rate(disk.write, 1_000_000.);
            seen.rate(disk.read_ops, 2000. * times);
            seen.rate(disk.write_ops, 3000. * times);
        }
        for nic in snapshot.nics.get().into_iter().flatten() {
            seen.rate(nic.rx, 5000. * nic.id.0 as f64);
            seen.rate(nic.tx, 1000. * nic.id.0 as f64);
        }
        if let Some(net) = snapshot.net.get() {
            seen.rate(net.tcp.map(|tcp| tcp.sent), 3000.);
            seen.rate(net.tcp.map(|tcp| tcp.resent), 1000.);
        }
        for card in snapshot.gpus.get().into_iter().flatten() {
            seen.ratio(card.load, 0.3);
            seen.ratio(card.engines[0].load, 0.1);
        }
        self.check_procs(snapshot, &mut seen);
        self.check_names(snapshot, &mut seen);
        self.right += seen.right;
        self.missing += seen.missing;
    }

    fn check_procs(&self, snapshot: &Snapshot, seen: &mut Seen) {
        let (Some(procs), Some(list)) = (snapshot.procs.get(), self.list) else {
            return;
        };
        assert_eq!(procs.rows.len(), self.alive(list).count());
        let wall = self.compared.map_or(0, |before| list - before);
        let mut sum = 0.;
        for (_, life) in self.alive(list) {
            let row = procs.get(self.id(life)).unwrap();
            if let Some(parent) = row.parent {
                let mut then = self.alive(life.start);
                let real = then.find(|(_, other)| other.pid == life.parent);
                assert_eq!(Some(parent), real.map(|(_, real)| self.id(real)));
            }
            let share = life.work as f64 / WHOLE as f64;
            let bytes = life.bytes as f64 * 1000.;
            let cpu = row.cpu.value().map(|cpu| f64::from(cpu.get()));
            sum += cpu.unwrap_or(0.);
            // One that has just started did less than it would do in the whole time.
            let is_old = self.compared.is_some_and(|before| life.start <= before);
            if is_old && wall >= 900 {
                seen.ratio(row.cpu, share);
            } else if is_old {
                // Over a short time, nobody can say what those did that are not in the list.
                assert!(cpu.is_none_or(|cpu| cpu >= share * 0.999));
            }
            let io = row.io_rate.map(|io| [io.read, io.write, io.other]);
            let disk = row.disk.map(|disk| [disk.read, disk.write, 0.]);
            for (rates, write) in [(io, 2.), (disk, 1.)] {
                let Sig::Value([read, written, other]) = rates else {
                    seen.missing += usize::from(is_old);
                    continue;
                };
                assert_eq!(other, 0.);
                if is_old {
                    seen.rate(Sig::Value(read), bytes);
                    seen.rate(Sig::Value(written), bytes * write);
                } else {
                    assert!(f64::from(read) <= bytes * 1.001, "{read} of {bytes}");
                }
            }
            if is_old {
                seen.rate(row.hard_faults, bytes);
            }
            // These are read at times of their own. Only who was there all the time has the same
            // rate in all of them.
            if life.start == 0 {
                let memory = row.gpu_mem.map(|memory| memory.dedicated as f32);
                seen.rate(memory, life.bytes as f64);
                seen.rate(row.net.map(|net| net.rx), bytes);
                seen.rate(row.net.map(|net| net.tx), bytes);
                seen.ratio(row.gpu.map(|gpu| gpu.load), share);
            }
        }
        assert!(sum <= 0.501, "more than the processors did: {sum}");
        let apps = snapshot.apps.get().unwrap();
        let of_groups = apps.iter().filter_map(|app| app.sum.cpu.value.into_value());
        let of_groups: f64 = of_groups.map(|share| f64::from(share.get())).sum();
        assert!((of_groups - sum).abs() < 1e-4, "{of_groups} and {sum}");
    }

    /// Nothing may be said about the wrong process, also when its number went to another one.
    fn check_names(&self, snapshot: &Snapshot, seen: &mut Seen) {
        let id = |place: usize| self.id(&self.lives[place]);
        if let Some(windows) = snapshot.windows.get() {
            for top in &windows.tops {
                assert_eq!(top.id, id(top.hwnd as usize));
                seen.right += 1;
            }
            for hung in &windows.hung {
                assert!(windows.tops.iter().any(|top| top.id == hung.id));
            }
            if let Some(focus) = windows.focus {
                let was_there = |life: &Life| {
                    let time = self.mono(life.start)..self.mono(life.end);
                    self.id(life) == focus.proc && time.contains(&focus.last_front)
                };
                assert!(self.lives.iter().any(was_there));
            }
        }
        for service in snapshot.services.get().into_iter().flatten() {
            let place = service.name.parse().unwrap();
            assert!(service.proc.is_none_or(|proc| proc == id(place)));
            seen.right += usize::from(service.proc.is_some());
        }
        let ports = snapshot.ports.as_ref().and_then(|ports| ports.get());
        for port in ports.into_iter().flatten() {
            let place = port.local.port().into();
            assert!(port.owner.is_none_or(|owner| owner == id(place)));
            seen.right += usize::from(port.owner.is_some());
        }
    }
}

/// Counts the values, and stops at the first one that is wrong.
#[derive(Default)]
struct Seen {
    right: usize,
    missing: usize,
}

impl Seen {
    fn rate(&mut self, shown: Sig<f32>, real: f64) {
        let Sig::Value(shown) = shown else {
            self.missing += 1;
            return;
        };
        let difference = (f64::from(shown) - real).abs();
        assert!(difference <= real * 1e-4, "{shown} instead of {real}");
        self.right += 1;
    }

    fn ratio(&mut self, shown: Sig<Ratio>, real: f64) {
        self.rate(shown.map(Ratio::get), real);
    }
}
