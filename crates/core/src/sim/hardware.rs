//! What the simulated PC says about its parts. All names are invented.

use super::pc::{Disk, Graphics, MIB, NIC, Pc};
use crate::model::{
    CpuInfo, DiskInfo, EngineKind, GpuInfo, GpuKind, MemoryInfo, NicInfo, NicKind, Sig, Statics,
    Why,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const KIB: u64 = 1 << 10;
const DAY_S: i64 = 86_400;

/// `start` is the calendar time at which the story begins.
pub(super) fn statics(pc: &Pc, start: i64) -> Statics {
    // Nothing measures heat in a virtual machine, and nobody knows the real parts below it.
    let is_virtual = pc.zones.is_empty();
    let cores = u64::from(pc.cores);
    let modern = pc.build >= 22000;
    Statics {
        os_build: pc.build,
        os_revision: if modern { 7171 } else { 6456 },
        arch: pc.arch,
        last_bios_ms: real(!is_virtual, if modern { 7_300 } else { 14_800 }),
        cpu: CpuInfo {
            name: Sig::Value(pc.processor.into()),
            logical: pc.logical,
            cores: Sig::Value(pc.cores),
            efficiency_cores: Sig::Value((pc.efficiency_cores > 0).then_some(pc.efficiency_cores)),
            sockets: Sig::Value(1),
            base_mhz: Sig::Value(pc.mhz),
            l1: Sig::Value(80 * KIB * cores),
            l2: Sig::Value(1280 * KIB * cores),
            l3: Sig::Value(2 * MIB * cores),
            virtualization: real(!is_virtual, true),
        },
        memory: MemoryInfo {
            reserved: Sig::Value(96 * MIB),
            speed: real(!is_virtual, if modern { 5600 } else { 2400 }),
            slots_used: real(!is_virtual, 2),
            slots: real(!is_virtual, if pc.wireless { 2 } else { 4 }),
            form_factor: real(!is_virtual, if pc.wireless { "SODIMM" } else { "DIMM" })
                .map(Into::into),
        },
        disks: pc.disks.iter().map(disk).collect(),
        nics: vec![nic(pc)],
        gpus: pc
            .graphics
            .iter()
            .enumerate()
            .map(|(place, card)| gpu(place, card, start))
            .collect(),
    }
}

fn real<T>(known: bool, value: T) -> Sig<T> {
    if known {
        Sig::Value(value)
    } else {
        Sig::Unavailable(Why::NotSupported)
    }
}

fn disk(disk: &Disk) -> DiskInfo {
    let drives: u64 = disk.drives.iter().map(|drive| drive.total).sum();
    DiskInfo {
        id: disk.id,
        model: Sig::Value(disk.model.into()),
        bus: Sig::Value(disk.bus.into()),
        media: disk.media,
        removable: disk.removable,
        // Windows keeps some space for itself that belongs to no drive.
        capacity: Sig::Value(drives + 900 * MIB),
    }
}

fn nic(pc: &Pc) -> NicInfo {
    NicInfo {
        id: NIC,
        name: if pc.wireless { "Wi-Fi" } else { "Ethernet" }.into(),
        description: if pc.wireless {
            "Fenwater Wireless 6E Adapter"
        } else {
            "Fenwater Gigabit Adapter"
        }
        .into(),
        kind: if pc.wireless {
            NicKind::WiFi
        } else {
            NicKind::Ethernet
        },
        // From the ranges that are kept free for examples.
        addresses: vec![
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 24)),
            IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 0, 0, 0, 0, 0x24)),
        ],
        dns_suffix: Some("lantern.example".into()),
    }
}

fn gpu(place: usize, card: &Graphics, start: i64) -> GpuInfo {
    let kinds = engines(card.kind);
    GpuInfo {
        id: card.id,
        kind: card.kind,
        name: Sig::Value(card.name.into()),
        engines: kinds.iter().map(|kind| (*kind, "".into())).collect(),
        driver_version: Sig::Value(format!("12.4.31{place}.77").into()),
        driver_date: Sig::Value(start - start.rem_euclid(DAY_S) - 94 * DAY_S),
        location: Sig::Value(format!("PCI bus {}, device 0, function 0", place + 1).into()),
        directx: Sig::Value(
            match card.kind {
                GpuKind::Gpu => "12 (FL 12.1)",
                GpuKind::Npu => "12 (FL 1.0: Compute)",
            }
            .into(),
        ),
    }
}

/// The parts of a card that work side by side.
pub(super) fn engines(kind: GpuKind) -> &'static [EngineKind] {
    match kind {
        GpuKind::Npu => &[EngineKind::Compute],
        GpuKind::Gpu => &[
            EngineKind::Graphics,
            EngineKind::Copy,
            EngineKind::Compute,
            EngineKind::VideoDecode,
            EngineKind::VideoEncode,
            EngineKind::VideoProcessing,
        ],
    }
}
