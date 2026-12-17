//! Counters, names and temperatures of the disks.
//!
//! A disk can sleep to save power, and a question for its name or size can wake it. So a disk is
//! asked first whether it is on. Only its counters are read at any time, because they are in the
//! memory of the PC.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    nt::Block,
    rounds::Turn,
    shared::{Change, Role},
    win::{
        device::{Device, device_names},
        devnode::{DevNode, interfaces},
    },
};
use std::{
    collections::HashMap,
    fs, mem,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tasklumen_core::model::{
    Collector, DeciC, DiskId, DiskInfo, Media, Mono, Row, Sig, SignalId, SignalSet, Ticks, Why,
    raw::{RawDisk, RawDiskCounters, RawTick, RawTransfer, Reading},
};
use windows::Win32::{
    Devices::Properties::DEVPKEY_Device_Service,
    Storage::FileSystem::{
        BusTypeAta, BusTypeMmc, BusTypeNvme, BusTypeRAID, BusTypeSas, BusTypeSata, BusTypeScsi,
        BusTypeSd, BusTypeSpaces, BusTypeUfs, BusTypeUsb, BusTypeVirtual, BusTypeiScsi,
        STORAGE_BUS_TYPE,
    },
    System::Ioctl::{
        GUID_DEVINTERFACE_DISK, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_PERFORMANCE,
        IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_ID,
        StorageDeviceProperty, StorageDeviceSeekPenaltyProperty, StorageDeviceTemperatureProperty,
    },
};

/// The load, and which disks there are. Their names go to [`crate::shared::Shared::change_statics`].
pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Disks,
    role: Role::Device,
    rows: &[Row::Fast, Row::Once],
    signals: SignalSet::of(&[
        SignalId::DiskActive,
        SignalId::DiskLatency,
        SignalId::DiskRead,
        SignalId::DiskWrite,
        SignalId::DiskReadOps,
        SignalId::DiskWriteOps,
        SignalId::DiskQueue,
        SignalId::DiskMedia,
        SignalId::DiskFixed,
    ]),
    changes: &[Change::Disks],
    early: true,
    on_bell: false,
    make: &|| Box::<Disks>::default(),
};

/// The temperatures. A question for them can hang where the counters still work, so it is asked much
/// later than those.
pub(crate) const SENSORS: Entry = Entry {
    collector: Collector::DiskSensors,
    role: Role::Device,
    rows: &[Row::DiskTemp],
    signals: SignalSet::of(&[SignalId::DiskTemp]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::<Sensors>::default(),
};

const LIST: Source = Source::part(Collector::Disks, 1);

/// How long until a disk that sleeps is asked again what it is.
const ASLEEP: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Disks {
    known: Vec<Known>,
    /// Counts up for a number that has another disk than before.
    generations: HashMap<u32, u32>,
}

/// A disk in the list.
struct Known {
    id: DiskId,
    /// `None` until it was on when somebody asked.
    facts: Option<Facts>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Facts {
    media: Media,
    removable: bool,
    bus: STORAGE_BUS_TYPE,
    model: Option<Arc<str>>,
    serial: Option<Arc<str>>,
    capacity: Sig<u64>,
}

impl Collect for Disks {
    fn collect(&mut self, turn: &Turn<'_>) {
        if turn.due(Row::Once) {
            self.look(turn);
        }
        if turn.due(Row::Fast) {
            for disk in &self.known {
                // Each disk is a source of its own, and is handed over at once: the next one can
                // hang.
                let number = disk.id.number;
                if let Some(reading) = turn.run(source(number), || counters(number)) {
                    turn.put(RawTick {
                        disks: vec![(disk.id, reading)],
                        ..RawTick::default()
                    });
                }
            }
        }
    }
}

const fn source(number: u32) -> Source {
    Source::of(Collector::Disks, number as u64)
}

impl Disks {
    /// Finds out which disks there are, and what they are.
    fn look(&mut self, turn: &Turn<'_>) {
        let Some(Reading { at, data }) = turn.run(LIST, numbers) else {
            return;
        };
        let list = data.map(|numbers| {
            let mut found = Vec::with_capacity(numbers.len());
            for number in numbers {
                let facts = turn.run(source(number), || facts(number));
                let facts = facts.and_then(|reading| reading.data.ok()).flatten();
                found.push((number, facts));
            }
            self.update(found);
            if self.known.iter().any(|disk| disk.facts.is_none()) {
                turn.again(ASLEEP);
            }
            turn.shared().change_statics(|statics| {
                statics.disks = self.known.iter().map(Known::info).collect();
            });
            self.known.iter().map(Known::raw).collect()
        });
        turn.put(RawTick {
            disk_list: Some(Reading { at, data: list }),
            ..RawTick::default()
        });
    }

    fn update(&mut self, found: Vec<(u32, Option<Facts>)>) {
        let before = mem::take(&mut self.known);
        for old in &before {
            if found.iter().all(|(number, _)| *number != old.id.number) {
                self.next_generation(old.id.number);
            }
        }
        for (number, facts) in found {
            let old = before.iter().find(|old| old.id.number == number);
            let old = old.and_then(|old| old.facts.as_ref());
            if let (Some(old), Some(new)) = (old, &facts)
                && !old.is_same(new)
            {
                self.next_generation(number);
            }
            let generation = self.generations.get(&number).copied().unwrap_or_default();
            self.known.push(Known {
                id: DiskId { number, generation },
                // A disk that sleeps is the one that was there before: a new one would be on.
                facts: facts.or_else(|| old.cloned()),
            });
        }
    }

    fn next_generation(&mut self, number: u32) {
        let generation = self.generations.entry(number).or_default();
        *generation = generation.saturating_add(1);
    }
}

impl Known {
    fn raw(&self) -> RawDisk {
        let facts = self.facts.as_ref();
        RawDisk {
            id: self.id,
            media: facts.map_or(Media::Unknown, |facts| facts.media),
            fixed: facts.is_none_or(Facts::is_fixed),
        }
    }

    fn info(&self) -> DiskInfo {
        let facts = self.facts.as_ref();
        let text = |value: fn(&Facts) -> Option<Arc<str>>| {
            let value = facts.map(|facts| Sig::from_option(value(facts), Why::NotSupported));
            value.unwrap_or(Sig::Unavailable(Why::NotSampledYet))
        };
        DiskInfo {
            id: self.id,
            model: text(|facts| facts.model.clone()),
            bus: text(|facts| bus_name(facts.bus).map(Arc::from)),
            media: facts.map_or(Media::Unknown, |facts| facts.media),
            removable: facts.is_some_and(|facts| facts.removable),
            capacity: facts.map_or(Sig::Unavailable(Why::NotSampledYet), |facts| facts.capacity),
        }
    }
}

impl Facts {
    /// Whether it stays in the PC.
    fn is_fixed(&self) -> bool {
        !self.removable && ![BusTypeUsb, BusTypeSd, BusTypeMmc].contains(&self.bus)
    }

    fn is_same(&self, other: &Self) -> bool {
        (&self.model, &self.serial, self.bus) == (&other.model, &other.serial, other.bus)
    }
}

fn bus_name(bus: STORAGE_BUS_TYPE) -> Option<&'static str> {
    let names = [
        (BusTypeNvme, "NVMe"),
        (BusTypeSata, "SATA"),
        (BusTypeAta, "ATA"),
        (BusTypeUsb, "USB"),
        (BusTypeScsi, "SCSI"),
        (BusTypeSas, "SAS"),
        (BusTypeiScsi, "iSCSI"),
        (BusTypeRAID, "RAID"),
        (BusTypeSd, "SD"),
        (BusTypeMmc, "MMC"),
        (BusTypeUfs, "UFS"),
        (BusTypeVirtual, "Virtual"),
        (BusTypeSpaces, "Storage Spaces"),
    ];
    let known = names.iter().find(|(known, _)| *known == bus);
    known.map(|(_, name)| *name)
}

fn open(number: u32) -> Result<Device, Why> {
    Device::open(&format!(r"\\.\PhysicalDrive{number}"))
}

/// The numbers can have gaps.
fn numbers() -> Result<Vec<u32>, Why> {
    let names = device_names()?;
    let number = |name: &String| name.strip_prefix("PhysicalDrive")?.parse().ok();
    let mut numbers: Vec<u32> = names.iter().filter_map(number).collect();
    numbers.sort_unstable();
    Ok(numbers)
}

/// `None`: it sleeps.
fn facts(number: u32) -> Result<Option<Facts>, Why> {
    let disk = open(number)?;
    if !disk.is_on()? {
        return Ok(None);
    }
    let mut room = [0; 128];
    let mut facts = property(&disk, StorageDeviceProperty, &mut room, descriptor)?;
    let penalty = StorageDeviceSeekPenaltyProperty;
    let has_to_move = property(&disk, penalty, &mut room, |answer| answer.u8(8));
    facts.media = match has_to_move {
        Ok(0) => Media::Ssd,
        Ok(_) => Media::Hdd,
        Err(_) if facts.bus == BusTypeNvme => Media::Ssd,
        Err(_) => Media::Unknown,
    };
    let code = IOCTL_DISK_GET_DRIVE_GEOMETRY_EX;
    // The size comes after the old way to describe a disk, which has 24 bytes.
    let size = disk.ask(code, &[], &mut room, |answer| answer.u64(24));
    facts.capacity = size.into();
    Ok(Some(facts))
}

fn property<T>(
    disk: &Device,
    property: STORAGE_PROPERTY_ID,
    room: &mut [u64],
    read: impl FnOnce(Block<'_>) -> Option<T>,
) -> Result<T, Why> {
    // Which property, the ordinary kind of question, and no more parameters.
    let question = [property.0.cast_unsigned(), 0, 0];
    disk.ask(IOCTL_STORAGE_QUERY_PROPERTY, &question, room, read)
}

/// Reads a `STORAGE_DEVICE_DESCRIPTOR`.
fn descriptor(answer: Block<'_>) -> Option<Facts> {
    // Places of text, from the beginning of the answer. 0 means that there is none.
    let text = |place| {
        let start = usize::try_from(answer.u32(place)?).ok()?;
        let rest = answer.rest(start).filter(|_| start > 0)?;
        let letters: Vec<u8> = (0..rest.len())
            .map_while(|place| rest.u8(place).filter(|letter| *letter != 0))
            .collect();
        Some(String::from_utf8_lossy(&letters).trim().to_owned())
    };
    let [vendor, product, serial] = [0x0C, 0x10, 0x18].map(|place| text(place).unwrap_or_default());
    // NVMe disks have a vendor that only repeats the bus.
    let model = match vendor.as_str() {
        "" | "NVMe" => product,
        vendor => format!("{vendor} {product}"),
    };
    let known = |text: &str| (!text.is_empty()).then(|| text.into());
    Some(Facts {
        media: Media::Unknown,
        removable: answer.u8(0x0A)? != 0,
        bus: STORAGE_BUS_TYPE(answer.i32(0x1C)?),
        model: known(model.trim()),
        serial: known(&serial),
        capacity: Sig::Unavailable(Why::NotSampledYet),
    })
}

/// It opens the disk each time. A handle that stays open can keep Windows from removing a disk
/// safely.
fn counters(number: u32) -> Result<RawDiskCounters, Why> {
    load(&open(number)?)
}

fn load(disk: &Device) -> Result<RawDiskCounters, Why> {
    disk.ask(IOCTL_DISK_PERFORMANCE, &[], &mut [0; 16], performance)
}

/// Reads a `DISK_PERFORMANCE`.
fn performance(answer: Block<'_>) -> Option<RawDiskCounters> {
    let time = |place| answer.u64(place).map(Ticks);
    Some(RawDiskCounters {
        bytes: RawTransfer {
            read: answer.u64(0x00)?,
            write: answer.u64(0x08)?,
        },
        read_time: time(0x10)?,
        write_time: time(0x18)?,
        idle_time: time(0x20)?,
        read_ops: answer.u32(0x28)?,
        write_ops: answer.u32(0x2C)?,
        queue: answer.u32(0x30)?,
        query_time: time(0x38)?,
    })
}

/// Only disks with one of these drivers are asked for their temperature. With others, above all
/// those for RAID, the question has crashed PCs.
const SAFE_DRIVERS: [&str; 3] = ["stornvme", "storahci", "atapi"];

/// A hard disk that had nothing to do for so long is left alone, so that it can go to sleep.
const IDLE: Duration = Duration::from_secs(5 * 60);

/// After so many errors in a row a disk is not asked again.
const ERRORS: u32 = 3;

/// The file that says that a disk is being asked for its temperature. If it is there at the start,
/// the last question never came back, and perhaps took the PC with it.
const MARK: &str = "disk-temperature.asking";

#[derive(Default)]
struct Sensors {
    mark: Mark,
    disks: HashMap<DiskId, Sensor>,
}

/// Where the mark goes.
#[derive(Clone, Default)]
enum Mark {
    /// Nobody has looked yet.
    #[default]
    Unknown,
    /// No disk may be asked: there is an old mark, or there is no folder for a new one.
    Never,
    File(PathBuf),
}

struct Sensor {
    safe: bool,
    errors: u32,
    /// How many transfers it had made, and when that number was seen for the first time.
    transfers: Option<([u32; 2], Mono)>,
}

impl Collect for Sensors {
    fn collect(&mut self, turn: &Turn<'_>) {
        if let Mark::Unknown = self.mark {
            let start = turn.orders().settled.as_deref();
            let folder = start.and_then(|start| start.data_folder.as_deref());
            self.mark = Mark::look(folder);
        }
        let statics = turn.shared().statics();
        let now = turn.shared().clock.now();
        turn.put(RawTick {
            disk_temps: turn.run(Collector::DiskSensors, || self.read(&statics.disks, now)),
            ..RawTick::default()
        });
    }
}

impl Mark {
    fn look(folder: Option<&Path>) -> Self {
        let file = folder.map(|folder| folder.join(MARK));
        // If nobody can say whether it is there, it counts as there.
        match file {
            Some(file) if matches!(file.try_exists(), Ok(false)) => Self::File(file),
            _ => Self::Never,
        }
    }
}

impl Sensors {
    fn read(&mut self, disks: &[DiskInfo], now: Mono) -> Result<Vec<(DiskId, Sig<DeciC>)>, Why> {
        let Mark::File(mark) = self.mark.clone() else {
            return Err(Why::NotSupported);
        };
        self.disks
            .retain(|id, _| disks.iter().any(|disk| disk.id == *id));
        if disks.iter().any(|disk| !self.disks.contains_key(&disk.id)) {
            let drivers = drivers();
            for disk in disks {
                let driver = drivers.get(&disk.id.number);
                self.disks.entry(disk.id).or_insert_with(|| Sensor {
                    safe: driver.is_some_and(|driver| is_safe(driver)),
                    errors: 0,
                    transfers: None,
                });
            }
        }
        let temperature = |disk: &DiskInfo| {
            let sensor = self.disks.get_mut(&disk.id);
            let value = sensor.map_or(Err(Why::NotSampledYet), |sensor| {
                sensor.read(disk, &mark, now)
            });
            (disk.id, value.into())
        };
        Ok(disks.iter().map(temperature).collect())
    }
}

impl Sensor {
    fn read(&mut self, info: &DiskInfo, mark: &Path, now: Mono) -> Result<DeciC, Why> {
        if !self.safe || self.errors >= ERRORS {
            return Err(Why::NotSupported);
        }
        let disk = open(info.id.number)?;
        if info.media != Media::Ssd && self.is_idle(load(&disk)?, now) || !disk.is_on()? {
            return Err(Why::NotSampledYet);
        }
        // Without the mark, nobody would know after a crash what caused it.
        fs::write(mark, []).map_err(|_| Why::SourceFailed)?;
        let property = property(
            &disk,
            StorageDeviceTemperatureProperty,
            &mut [0; 64],
            degrees,
        );
        if let Err(error) = fs::remove_file(mark) {
            log::warn!("the mark of the disk temperatures stays: {error}");
        }
        self.errors = match property {
            Ok(_) => 0,
            Err(_) => self.errors.saturating_add(1),
        };
        property?.ok_or(Why::NotSupported)
    }

    fn is_idle(&mut self, load: RawDiskCounters, now: Mono) -> bool {
        let transfers = [load.read_ops, load.write_ops];
        let since = match self.transfers {
            Some((before, since)) if before == transfers => since,
            _ => now,
        };
        self.transfers = Some((transfers, since));
        now.since(since) >= IDLE
    }
}

fn is_safe(driver: &str) -> bool {
    SAFE_DRIVERS
        .iter()
        .any(|safe| safe.eq_ignore_ascii_case(driver))
}

/// The driver of what each disk is connected to.
fn drivers() -> HashMap<u32, String> {
    let driver = |path: &String| {
        let code = IOCTL_STORAGE_GET_DEVICE_NUMBER;
        // The kind of device comes before its number.
        let number = Device::open(path)?.ask(code, &[], &mut [0; 2], |answer| answer.u32(4))?;
        let parent = DevNode::of_interface(path)?.parent()?;
        Ok::<_, Why>((number, parent.text(&DEVPKEY_Device_Service)?))
    };
    let disks = interfaces(&GUID_DEVINTERFACE_DISK).unwrap_or_default();
    disks.iter().filter_map(|path| driver(path).ok()).collect()
}

/// Reads a `STORAGE_TEMPERATURE_DATA_DESCRIPTOR`. `Some(None)`: the disk says nothing that can be
/// true.
fn degrees(answer: Block<'_>) -> Option<Option<DeciC>> {
    let count = answer.u16(0x0C)?.into();
    let mut sensors = answer.entries(0x18, count, 0x10)?;
    // Number 0 stands for the whole disk.
    let whole = sensors.find(|sensor| sensor.u16(0) == Some(0));
    let celsius = whole.and_then(|sensor| sensor.i16(2));
    let celsius = celsius.filter(|celsius| *celsius != 0 && (-40..=125).contains(celsius));
    Some(celsius.map(|celsius| DeciC(celsius.saturating_mul(10))))
}

#[cfg(test)]
mod tests;
