//! What the PC is made of. It is read once, and again when the hardware changes.

use super::{Arch, DiskId, EngineKind, GpuId, GpuKind, Media, NicId, Sig, Why};
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, sync::Arc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Statics {
    pub os_build: u32,
    /// The part of the version after the build, which every monthly update raises.
    pub os_revision: u32,
    pub arch: Arch,
    /// How long the PC needed before Windows started to load.
    pub last_bios_ms: Sig<u32>,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub disks: Vec<DiskInfo>,
    pub nics: Vec<NicInfo>,
    pub gpus: Vec<GpuInfo>,
}

impl Statics {
    /// What is known right at the start. The rest follows once the window is there.
    pub fn at_start(os_build: u32, os_revision: u32, arch: Arch, logical: u32) -> Self {
        let wait = Why::NotSampledYet;
        Self {
            os_build,
            os_revision,
            arch,
            last_bios_ms: Sig::Unavailable(wait),
            cpu: CpuInfo {
                name: Sig::Unavailable(wait),
                logical,
                cores: Sig::Unavailable(wait),
                efficiency_cores: Sig::Unavailable(wait),
                sockets: Sig::Unavailable(wait),
                base_mhz: Sig::Unavailable(wait),
                l1: Sig::Unavailable(wait),
                l2: Sig::Unavailable(wait),
                l3: Sig::Unavailable(wait),
                virtualization: Sig::Unavailable(wait),
            },
            memory: MemoryInfo {
                reserved: Sig::Unavailable(wait),
                speed: Sig::Unavailable(wait),
                slots_used: Sig::Unavailable(wait),
                slots: Sig::Unavailable(wait),
                form_factor: Sig::Unavailable(wait),
            },
            disks: Vec::new(),
            nics: Vec::new(),
            gpus: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CpuInfo {
    pub name: Sig<Arc<str>>,
    /// Logical processors that are in use, of all groups. Every share of the processor is a share
    /// of these.
    pub logical: u32,
    pub cores: Sig<u32>,
    /// `Value(None)`: all cores are equal.
    pub efficiency_cores: Sig<Option<u32>>,
    pub sockets: Sig<u32>,
    pub base_mhz: Sig<u32>,
    /// Bytes of all caches of this level together.
    pub l1: Sig<u64>,
    pub l2: Sig<u64>,
    pub l3: Sig<u64>,
    pub virtualization: Sig<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemoryInfo {
    /// Installed, but kept for the hardware.
    pub reserved: Sig<u64>,
    /// Million transfers per second.
    pub speed: Sig<u32>,
    pub slots_used: Sig<u32>,
    pub slots: Sig<u32>,
    pub form_factor: Sig<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiskInfo {
    pub id: DiskId,
    pub model: Sig<Arc<str>>,
    /// How it is connected, such as "NVMe".
    pub bus: Sig<Arc<str>>,
    pub media: Media,
    pub removable: bool,
    pub capacity: Sig<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NicInfo {
    pub id: NicId,
    /// The name that the user can change, such as "Wi-Fi".
    pub name: Arc<str>,
    /// The name of the hardware.
    pub description: Arc<str>,
    pub kind: NicKind,
    /// Only for the screen of this PC.
    pub addresses: Vec<IpAddr>,
    pub dns_suffix: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NicKind {
    Ethernet,
    WiFi,
    Mobile,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub id: GpuId,
    pub kind: GpuKind,
    pub name: Sig<Arc<str>>,
    /// The name that the driver gives an engine is empty when the kind says it all.
    pub engines: Vec<(EngineKind, Arc<str>)>,
    pub driver_version: Sig<Arc<str>>,
    /// Seconds since 1970, UTC.
    pub driver_date: Sig<i64>,
    /// Where it is plugged in.
    pub location: Sig<Arc<str>>,
    pub directx: Sig<Arc<str>>,
}
