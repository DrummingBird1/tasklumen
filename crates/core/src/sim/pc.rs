//! The hardware of a PC that does not exist.

use crate::model::{Arch, DiskId, GpuId, GpuKind, Media, NicId};

pub(super) const MIB: u64 = 1 << 20;
pub(super) const GIB: u64 = 1 << 30;

/// The PC on which a scenario takes place. Start with one of the usual ones and change what matters.
#[derive(Clone, Debug)]
pub struct Pc {
    pub(super) build: u32,
    pub(super) arch: Arch,
    pub(super) processor: &'static str,
    pub(super) cores: u32,
    pub(super) efficiency_cores: u32,
    pub(super) logical: u32,
    pub(super) mhz: u32,
    pub(super) memory: u64,
    pub(super) page_file: u64,
    pub(super) disks: Vec<Disk>,
    pub(super) graphics: Vec<Graphics>,
    /// Bits per second, receiving and sending.
    pub(super) link: (u64, u64),
    pub(super) wireless: bool,
    /// From 0 to 1.
    pub(super) battery: Option<f64>,
    pub(super) plugged_in: bool,
    /// Names of the places where Windows measures heat.
    pub(super) zones: &'static [&'static str],
    /// The optional service of Tasklumen runs.
    pub(super) service: bool,
    /// How long it has been running when the story begins, in seconds.
    pub(super) up_s: u64,
    /// How long ago the user signed in, in seconds.
    pub(super) signed_in_s: u64,
    /// What the usual apps do, compared with a usual day.
    pub(super) everyday: f64,
    /// The user looks at Tasklumen, and the app that counts is behind it.
    pub(super) tasklumen_in_front: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Disk {
    pub(super) id: DiskId,
    pub(super) media: Media,
    pub(super) removable: bool,
    pub(super) model: &'static str,
    pub(super) bus: &'static str,
    pub(super) drives: Vec<Drive>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Drive {
    pub(super) letter: char,
    pub(super) total: u64,
    pub(super) free: u64,
}

#[derive(Clone, Debug)]
pub(super) struct Graphics {
    pub(super) id: GpuId,
    pub(super) kind: GpuKind,
    pub(super) name: &'static str,
    /// Memory of its own. 0 for a card that shares the memory of the PC.
    pub(super) dedicated: u64,
    /// Whether its driver says how busy it is.
    pub(super) speaks: bool,
}

pub(super) const NIC: NicId = NicId(0x0006_0080_0000_0000);

const SHARED_GRAPHICS: GpuId = GpuId(0x1_2A40);
const OWN_GRAPHICS: GpuId = GpuId(0x1_5B10);
const NEURAL: GpuId = GpuId(0x1_7C20);

fn disk(number: u32, media: Media, model: &'static str, bus: &'static str, drive: Drive) -> Disk {
    Disk {
        id: DiskId {
            number,
            generation: 0,
        },
        media,
        removable: false,
        model,
        bus,
        drives: vec![drive],
    }
}

fn drive(letter: char, total_gib: u64, free_gib: u64) -> Drive {
    Drive {
        letter,
        total: total_gib * GIB,
        free: free_gib * GIB,
    }
}

impl Pc {
    /// 8 processors, 16 GB, one SSD, graphics that share the memory.
    pub fn laptop() -> Self {
        Self {
            build: 26200,
            arch: Arch::X64,
            processor: "Ferrowick K7 8420",
            cores: 6,
            efficiency_cores: 4,
            logical: 8,
            mhz: 2400,
            memory: 16 * GIB,
            page_file: 4 * GIB,
            disks: vec![disk(
                0,
                Media::Ssd,
                "Tarnwell S500 512 GB",
                "NVMe",
                drive('C', 475, 168),
            )],
            graphics: vec![
                Graphics {
                    id: SHARED_GRAPHICS,
                    kind: GpuKind::Gpu,
                    name: "Ferrowick Graphics",
                    dedicated: 0,
                    speaks: true,
                },
                Graphics {
                    id: NEURAL,
                    kind: GpuKind::Npu,
                    name: "Ferrowick AI Engine",
                    dedicated: 0,
                    speaks: true,
                },
            ],
            link: (866_000_000, 866_000_000),
            wireless: true,
            battery: Some(0.82),
            plugged_in: true,
            zones: &["\\_TZ.THRM", "\\_TZ.SKIN"],
            service: true,
            up_s: 11_520,
            signed_in_s: 11_460,
            everyday: 1.0,
            tasklumen_in_front: false,
        }
    }

    /// 16 processors, 32 GB, an SSD for Windows and a hard disk for files, a graphics card with 12 GB.
    pub fn desktop() -> Self {
        Self {
            processor: "Ferrowick K9 9700",
            cores: 8,
            efficiency_cores: 0,
            logical: 16,
            mhz: 3800,
            memory: 32 * GIB,
            page_file: 8 * GIB,
            disks: vec![
                disk(
                    0,
                    Media::Ssd,
                    "Tarnwell S900 1 TB",
                    "NVMe",
                    drive('C', 931, 402),
                ),
                disk(
                    1,
                    Media::Hdd,
                    "Tarnwell D200 2 TB",
                    "SATA",
                    drive('D', 1863, 720),
                ),
            ],
            graphics: vec![Graphics {
                id: OWN_GRAPHICS,
                kind: GpuKind::Gpu,
                name: "Cobaltine V60",
                dedicated: 12 * GIB,
                speaks: true,
            }],
            link: (1_000_000_000, 1_000_000_000),
            wireless: false,
            battery: None,
            zones: &["\\_TZ.TZ00"],
            ..Self::laptop()
        }
    }

    /// 4 processors, 8 GB and a hard disk, with Windows 10.
    pub fn old() -> Self {
        Self {
            build: 19045,
            processor: "Ferrowick C4 3100",
            cores: 4,
            efficiency_cores: 0,
            logical: 4,
            mhz: 3100,
            memory: 8 * GIB,
            page_file: 3 * GIB,
            disks: vec![disk(
                0,
                Media::Hdd,
                "Tarnwell D50 1 TB",
                "SATA",
                drive('C', 930, 310),
            )],
            graphics: vec![Graphics {
                id: SHARED_GRAPHICS,
                kind: GpuKind::Gpu,
                name: "Ferrowick Basic Graphics",
                dedicated: 0,
                speaks: true,
            }],
            link: (1_000_000_000, 1_000_000_000),
            wireless: false,
            battery: None,
            zones: &["\\_TZ.TZ00"],
            service: false,
            ..Self::laptop()
        }
    }

    /// A virtual machine with Windows 10: 2 processors, 3 GB, nothing that measures heat.
    pub fn virtual_machine() -> Self {
        Self {
            cores: 2,
            logical: 2,
            mhz: 2600,
            memory: 3 * GIB,
            page_file: 2 * GIB,
            disks: vec![disk(
                0,
                Media::Ssd,
                "Virtual Disk",
                "SAS",
                drive('C', 63, 22),
            )],
            graphics: Vec::new(),
            zones: &[],
            ..Self::old()
        }
    }

    /// 96 processors, more than one processor group can hold, and 128 GB.
    pub fn workstation() -> Self {
        Self {
            processor: "Ferrowick W96",
            cores: 48,
            logical: 96,
            mhz: 2900,
            memory: 128 * GIB,
            page_file: 16 * GIB,
            ..Self::desktop()
        }
    }

    /// A small tablet with an ARM processor: 4 GB and 32 GB of storage.
    pub fn tablet() -> Self {
        Self {
            arch: Arch::Arm64,
            processor: "Wrenlow A8",
            cores: 8,
            logical: 8,
            mhz: 2000,
            memory: 4 * GIB,
            page_file: 2 * GIB,
            disks: vec![disk(0, Media::Ssd, "Tarnwell E32", "SD", drive('C', 28, 4))],
            service: false,
            battery: Some(0.64),
            plugged_in: false,
            ..Self::laptop()
        }
    }

    pub fn with_processors(mut self, logical: u32) -> Self {
        self.logical = logical;
        self.cores = self.cores.max(logical / 2).min(logical);
        self.efficiency_cores = self.efficiency_cores.min(self.cores);
        self
    }

    pub fn with_memory(mut self, gib: u64) -> Self {
        self.memory = gib * GIB;
        self
    }

    pub fn with_page_file(mut self, mib: u64) -> Self {
        self.page_file = mib * MIB;
        self
    }

    /// Windows lies on a hard disk.
    pub fn with_hard_disk(mut self) -> Self {
        self.disks[0].media = Media::Hdd;
        self.disks[0].model = "Tarnwell D50 1 TB";
        self.disks[0].bus = "SATA";
        self
    }

    pub fn with_drive(mut self, letter: char, total_mib: u64, free_mib: u64) -> Self {
        for drive in self.disks.iter_mut().flat_map(|disk| &mut disk.drives) {
            if drive.letter == letter {
                (drive.total, drive.free) = (total_mib * MIB, free_mib * MIB);
            }
        }
        self
    }

    /// A memory stick with a drive of its own.
    pub fn with_usb_stick(mut self, letter: char) -> Self {
        let number = self.disks.len() as u32;
        let mut stick = disk(
            number,
            Media::Unknown,
            "Tarnwell Stick 64 GB",
            "USB",
            drive(letter, 58, 21),
        );
        stick.removable = true;
        self.disks.push(stick);
        self
    }

    /// The drivers of its graphics do not say how busy they are.
    pub fn with_silent_graphics(mut self) -> Self {
        for graphics in &mut self.graphics {
            graphics.speaks = false;
        }
        self
    }

    /// Bits per second in both directions.
    pub fn with_link(mut self, receive: u64, send: u64) -> Self {
        self.link = (receive, send);
        self
    }

    pub fn on_battery(mut self, charge: f64) -> Self {
        self.battery = Some(charge);
        self.plugged_in = false;
        self
    }

    pub fn without_service(mut self) -> Self {
        self.service = false;
        self
    }

    /// Windows started, and the user signed in, so many seconds before the story begins.
    pub fn started_before(mut self, up_s: u64, signed_in_s: u64) -> Self {
        self.up_s = up_s;
        self.signed_in_s = signed_in_s.min(up_s);
        self
    }

    /// The usual apps are open and do next to nothing.
    pub fn at_rest(mut self) -> Self {
        self.everyday = 0.3;
        self
    }

    /// Nobody is there, and next to nothing happens.
    pub fn left_alone(mut self) -> Self {
        self.everyday = 0.01;
        self
    }

    /// The window of Tasklumen is in front.
    pub fn seen_through_tasklumen(mut self) -> Self {
        self.tasklumen_in_front = true;
        self
    }

    /// The place of the disk with this drive in the list of disks.
    pub(super) fn disk_of(&self, letter: char) -> Option<usize> {
        self.disks
            .iter()
            .position(|disk| disk.drives.iter().any(|drive| drive.letter == letter))
    }
}
