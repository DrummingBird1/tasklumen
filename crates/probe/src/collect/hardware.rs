//! Names and sizes of the processor and the memory.

use super::{Collect, Entry};
use crate::{
    nt::{Block, bytes, system::hypervisor_is_there},
    rounds::Turn,
    shared::Role,
    win::{
        hardware::{firmware_table, installed_memory, processor_parts, virtualization_is_free},
        logical_processors, power,
        sampling::memory,
    },
};
use std::collections::BTreeMap;
use tasklumen_core::model::{
    Collector, CpuInfo, MemoryInfo, Row, Sig, SignalSet, Why, raw::Reading,
};
use windows::Win32::System::SystemInformation::{
    LOGICAL_PROCESSOR_RELATIONSHIP, RelationCache, RelationProcessorCore, RelationProcessorPackage,
};
use windows_registry::LOCAL_MACHINE;

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Hardware,
    role: Role::Worker,
    rows: &[Row::Once],
    signals: SignalSet::EMPTY,
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::new(Once),
};

/// The parts of [`tasklumen_core::model::Statics`] that are read once. Disks, network adapters and
/// graphics cards can change, so the thread that reads them keeps their names up to date.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hardware {
    pub(crate) cpu: CpuInfo,
    pub(crate) memory: MemoryInfo,
    pub(crate) last_bios_ms: Sig<u32>,
}

struct Once;

impl Collect for Once {
    fn collect(&mut self, turn: &Turn<'_>) {
        if let Some(Reading {
            data: Ok(hardware), ..
        }) = turn.run(Collector::Hardware, read)
        {
            turn.shared().change_statics(|statics| {
                statics.cpu = hardware.cpu;
                statics.memory = hardware.memory;
                statics.last_bios_ms = hardware.last_bios_ms;
            });
        }
    }
}

fn read() -> Result<Hardware, Why> {
    let modules = firmware_table().and_then(|(room, length)| {
        let table = bytes(&room).get(..length).unwrap_or_default();
        Modules::of(Block::new(table)).ok_or(Why::SourceFailed)
    });
    Ok(Hardware {
        cpu: processor(modules.as_ref().is_ok_and(|all| all.is_virtual)),
        memory: memory_of(modules),
        last_bios_ms: LOCAL_MACHINE
            .open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
            .and_then(|key| key.get_u32("FwPOSTTime"))
            .ok()
            .filter(|time| *time > 0)
            .ok_or(Why::NotSupported)
            .into(),
    })
}

fn processor(is_virtual: bool) -> CpuInfo {
    let key = LOCAL_MACHINE.open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let name = key.as_ref().ok();
    let name = name.and_then(|key| key.get_string("ProcessorNameString").ok());
    let base = power::processors().ok();
    let base = base.and_then(|all| all.iter().map(|one| one.MaxMhz).max());
    let base = base.or_else(|| key.ok()?.get_u32("~MHz").ok());
    let parts = processor_parts().and_then(|(room, length)| {
        let list = bytes(&room).get(..length).unwrap_or_default();
        Parts::of(Block::new(list)).ok_or(Why::SourceFailed)
    });
    let part = |of: fn(&Parts) -> u64| parts.as_ref().map(of).map_err(|why| *why);
    let count = |of: fn(&Parts) -> u32| Sig::from(parts.as_ref().map(of).map_err(|why| *why));
    let cache = |of: fn(&Parts) -> u64| {
        // A virtual machine can have none, and that only means that it does not say.
        Sig::from(part(of).and_then(|size| {
            if size > 0 {
                Ok(size)
            } else {
                Err(Why::NotSupported)
            }
        }))
    };
    CpuInfo {
        // Some names are filled up with spaces.
        name: Sig::from_option(
            name.map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|name| !name.is_empty())
                .map(Into::into),
            Why::SourceFailed,
        ),
        logical: logical_processors(),
        cores: count(|parts| parts.cores),
        efficiency_cores: parts
            .as_ref()
            .map(Parts::efficiency_cores)
            .map_err(|why| *why)
            .into(),
        sockets: count(|parts| parts.sockets),
        base_mhz: Sig::from_option(base.filter(|mhz| *mhz > 0), Why::SourceFailed),
        l1: cache(|parts| parts.caches[0]),
        l2: cache(|parts| parts.caches[1]),
        l3: cache(|parts| parts.caches[2]),
        virtualization: virtualization(is_virtual).into(),
    }
}

/// Windows itself often runs on top of a hypervisor, and then the processor says no to everybody
/// else. So that means yes, except inside of a virtual machine, where nobody knows.
fn virtualization(is_virtual: bool) -> Result<bool, Why> {
    if virtualization_is_free() {
        return Ok(true);
    }
    match hypervisor_is_there() {
        Ok(false) => Ok(false),
        Ok(true) if !is_virtual => Ok(true),
        Ok(true) => Err(Why::NotSupported),
        Err(why) => Err(why),
    }
}

fn memory_of(modules: Result<Modules, Why>) -> MemoryInfo {
    let reserved = installed_memory().and_then(|installed| {
        let (usable, _) = memory()?;
        installed.checked_sub(usable).ok_or(Why::SourceFailed)
    });
    // The table of a virtual machine can be there without a word about the memory.
    let modules = modules.and_then(|all| {
        if all.slots > 0 {
            Ok(all)
        } else {
            Err(Why::NotSupported)
        }
    });
    let modules = modules.as_ref().map_err(|why| *why);
    MemoryInfo {
        reserved: reserved.into(),
        speed: modules
            .and_then(|all| all.speed.ok_or(Why::NotSupported))
            .into(),
        slots_used: modules.map(|all| all.used).into(),
        slots: modules.map(|all| all.slots).into(),
        form_factor: modules
            .and_then(|all| all.form.ok_or(Why::NotSupported))
            .map(Into::into)
            .into(),
    }
}

/// What the processor is made of.
#[derive(Debug, Default, PartialEq)]
struct Parts {
    cores: u32,
    sockets: u32,
    /// How many cores there are of each kind. A higher number is a faster kind.
    kinds: BTreeMap<u8, u32>,
    /// All caches of the first, the second and the third level.
    caches: [u64; 3],
}

impl Parts {
    /// `None` if the list is damaged, or if there is no core in it.
    fn of(mut list: Block<'_>) -> Option<Self> {
        let mut parts = Self::default();
        while list.len() > 0 {
            let size = list.u32(4)? as usize;
            if size < 8 {
                return None;
            }
            match LOGICAL_PROCESSOR_RELATIONSHIP(list.i32(0)?) {
                kind if kind == RelationProcessorCore => {
                    parts.cores = parts.cores.saturating_add(1);
                    let kind = parts.kinds.entry(list.u8(9)?).or_default();
                    *kind = kind.saturating_add(1);
                }
                kind if kind == RelationProcessorPackage => {
                    parts.sockets = parts.sockets.saturating_add(1)
                }
                kind if kind == RelationCache => {
                    let level = usize::from(list.u8(8)?).checked_sub(1)?;
                    let size = u64::from(list.u32(12)?);
                    if let Some(all) = parts.caches.get_mut(level) {
                        *all = all.saturating_add(size);
                    }
                }
                _ => {}
            }
            list = list.rest(size)?;
        }
        (parts.cores > 0).then_some(parts)
    }

    /// `None` if all cores are equal.
    fn efficiency_cores(&self) -> Option<u32> {
        let slower = self.kinds.values().rev().skip(1);
        (self.kinds.len() > 1).then(|| slower.sum())
    }
}

/// What the firmware says about the memory.
#[derive(Debug, Default, PartialEq)]
struct Modules {
    slots: u32,
    used: u32,
    speed: Option<u32>,
    form: Option<&'static str>,
    /// This PC is a virtual machine, and says so.
    is_virtual: bool,
}

impl Modules {
    /// The table is a list of structures. Each has a kind, its length, a number, its values, and
    /// then texts that end with two zeros.
    fn of(table: Block<'_>) -> Option<Self> {
        const HEADER: usize = 8;
        let mut rest = table.part(HEADER, table.u32(4)? as usize)?;
        let mut found = Self::default();
        // Arrays that are no main memory, such as the memory of the firmware itself.
        let mut others = Vec::new();
        let mut slots = Vec::new();
        while rest.len() >= 4 {
            let length = usize::from(rest.u8(1)?);
            if length < 4 {
                return None;
            }
            let one = rest.part(0, length)?;
            match one.u8(0)? {
                0 => found.is_virtual = one.u8(0x13).is_some_and(|bits| bits & 0x10 != 0),
                16 if one.u8(5) != Some(3) => others.push(one.u16(2)?),
                17 => slots.push(one),
                127 => break,
                _ => {}
            }
            rest = rest.rest(end_of_texts(rest, length)?)?;
        }
        slots.retain(|slot| slot.u16(4).is_some_and(|array| !others.contains(&array)));
        found.slots = u32::try_from(slots.len()).ok()?;
        for slot in slots
            .iter()
            .filter(|slot| slot.u16(0x0C).is_some_and(|size| size != 0))
        {
            found.used = found.used.saturating_add(1);
            found.speed = found.speed.max(speed(*slot));
            found.form = found.form.or(slot.u8(0x0E).and_then(form));
        }
        Some(found)
    }
}

/// Where the next structure begins. `None` if this one does not end.
fn end_of_texts(structure: Block<'_>, length: usize) -> Option<usize> {
    let mut place = length;
    while structure.u16(place)? != 0 {
        place = place.checked_add(1)?;
    }
    place.checked_add(2)
}

/// The speed at which the module runs. Older tables only know the speed it was made for.
fn speed(slot: Block<'_>) -> Option<u32> {
    let one = |short, long| match slot.u16(short)? {
        0 => None,
        // It does not fit, so it is in another place.
        u16::MAX => slot.u32(long).filter(|speed| *speed > 0),
        speed => Some(speed.into()),
    };
    one(0x20, 0x58).or_else(|| one(0x15, 0x54))
}

fn form(number: u8) -> Option<&'static str> {
    Some(match number {
        0x03 => "SIMM",
        0x05 => "Chip",
        0x09 => "DIMM",
        0x0B => "Row of chips",
        0x0C => "RIMM",
        0x0D => "SODIMM",
        0x0F => "FB-DIMM",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_has_a_processor_and_memory() {
        let hardware = read().unwrap();
        let cpu = &hardware.cpu;
        assert!(cpu.name.value().is_some_and(|name| !name.contains("  ")));
        let cores = *cpu.cores.value().unwrap();
        assert!(cores >= 1 && cores <= cpu.logical);
        assert!(*cpu.sockets.value().unwrap() >= 1);
        if let Sig::Value(Some(slower)) = cpu.efficiency_cores {
            assert!(slower < cores);
        }
        if let (Some(used), Some(slots)) = (
            hardware.memory.slots_used.value(),
            hardware.memory.slots.value(),
        ) {
            assert!(used <= slots);
        }
        println!("{hardware:#?}");
    }

    fn core(kind: u8) -> Vec<u8> {
        let mut bytes = vec![0; 48];
        bytes[4] = 48;
        bytes[9] = kind;
        bytes
    }

    #[test]
    fn the_slower_cores_are_counted() {
        let mixed = [core(1), core(0), core(1), core(0), core(0)].concat();
        let parts = Parts::of(Block::new(&mixed)).unwrap();
        assert_eq!((parts.cores, parts.efficiency_cores()), (5, Some(3)));
        let equal = Parts::of(Block::new(&core(0))).unwrap();
        assert_eq!(equal.efficiency_cores(), None);
        // The list ends in the middle of an entry.
        assert_eq!(Parts::of(Block::new(&mixed[..100])), None);
        assert_eq!(Parts::of(Block::new(&[0; 48])), None);
        assert_eq!(Parts::of(Block::new(&[])), None);
    }

    fn table(structures: &[&[u8]]) -> Vec<u8> {
        let list = structures.concat();
        let mut table = vec![0, 3, 2, 0];
        table.extend((list.len() as u32).to_le_bytes());
        table.extend(list);
        table
    }

    fn slot(array: u8, size: u8, speed: u16) -> Vec<u8> {
        let mut bytes = vec![0; 0x22];
        bytes[0] = 17;
        bytes[1] = 0x22;
        bytes[4] = array;
        bytes[0x0C] = size;
        bytes[0x0E] = 0x0D;
        bytes[0x15..0x17].copy_from_slice(&3200_u16.to_le_bytes());
        bytes[0x20..].copy_from_slice(&speed.to_le_bytes());
        bytes.extend(b"Bank 0\0A maker\0\0");
        bytes
    }

    #[test]
    fn only_slots_of_the_main_memory_count() {
        let array = |number, what| vec![16, 6, number, 0, 3, what, 0, 0];
        let found = Modules::of(Block::new(&table(&[
            &array(1, 3),
            &array(2, 7),
            &slot(1, 16, 2933),
            &slot(1, 0, 0),
            &slot(1, 16, 0),
            &slot(2, 1, 9999),
            &[127, 4, 0, 0, 0, 0],
        ])));
        let expected = Modules {
            slots: 3,
            used: 2,
            speed: Some(3200),
            form: Some("SODIMM"),
            is_virtual: false,
        };
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_damaged_table_says_nothing() {
        let good = table(&[&slot(1, 16, 2933)]);
        for length in 0..good.len() {
            assert_eq!(Modules::of(Block::new(&good[..length])), None, "{length}");
        }
        assert_eq!(
            Modules::of(Block::new(&table(&[&[17, 2, 0, 0, 0, 0]]))),
            None
        );
        assert_eq!(
            Modules::of(Block::new(&table(&[&[17, 4, 0, 0, 1, 1]]))),
            None
        );
    }
}
