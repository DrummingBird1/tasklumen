//! Drives: on which disks they lie, what is on them, and how much space is free.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    rounds::Turn,
    shared::{Change, Role},
    win::{
        device::{Device, drive_space, drives},
        windows_folder,
    },
};
use tasklumen_core::model::{
    Collector, DiskId, DiskInfo, Row, Sig, SignalId, SignalSet, Why,
    raw::{RawSpace, RawTick, RawVolume},
};
use windows::Win32::Storage::FileSystem::IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS;

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Volumes,
    role: Role::Device,
    rows: &[Row::Space, Row::Once],
    signals: SignalSet::of(&[
        SignalId::VolMap,
        SignalId::VolFree,
        SignalId::VolTotal,
        // What is on a disk is what is on its drives.
        SignalId::DiskRoles,
    ]),
    changes: &[Change::Volumes, Change::Disks],
    early: true,
    on_bell: false,
    make: &|| Box::new(Volumes),
};

const MAP: Source = Source::part(Collector::Volumes, 1);
const SPACE: Source = Source::part(Collector::Volumes, 2);

struct Volumes;

impl Collect for Volumes {
    fn collect(&mut self, turn: &Turn<'_>) {
        if turn.due(Row::Once) {
            turn.put(RawTick {
                volumes: turn.run(MAP, || map(&turn.shared().statics().disks)),
                ..RawTick::default()
            });
        }
        if turn.due(Row::Space) {
            turn.put(RawTick {
                space: turn.run(SPACE, space),
                ..RawTick::default()
            });
        }
    }
}

fn map(known: &[DiskInfo]) -> Result<Vec<RawVolume>, Why> {
    let windows = letter_of(windows_folder());
    let pagefiles = pagefile_drives();
    let volume = |(letter, removable)| {
        let disks = disks_below(letter);
        // A reader for memory cards has a letter also when there is no card in it.
        if removable && disks.is_err() {
            return None;
        }
        let disks = disks.unwrap_or_default();
        Some(RawVolume {
            letter,
            disks: disks.iter().map(|number| id_of(*number, known)).collect(),
            windows: windows == Some(letter),
            pagefile: pagefiles.contains(&letter),
        })
    };
    Ok(drives().into_iter().filter_map(volume).collect())
}

/// The list of the disks was made just before on the same thread.
fn id_of(number: u32, known: &[DiskInfo]) -> DiskId {
    let mut known = known.iter().map(|disk| disk.id);
    let generation = 0;
    known
        .find(|id| id.number == number)
        .unwrap_or(DiskId { number, generation })
}

/// The numbers of the disks on which a drive lies.
fn disks_below(letter: char) -> Result<Vec<u32>, Why> {
    /// More than a drive ever has.
    const PARTS: usize = 85;
    let drive = Device::open(&format!(r"\\.\{letter}:"))?;
    let code = IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS;
    let mut disks = drive.ask(code, &[], &mut [0; 256], |answer| {
        // After the number of parts comes a gap. Each part has the number of its disk, a gap, where
        // it begins and how long it is.
        let count = usize::try_from(answer.u32(0)?).ok()?;
        let parts = answer.entries(8, count.min(PARTS), 24)?;
        parts.map(|part| part.u32(0)).collect::<Option<Vec<_>>>()
    })?;
    disks.sort_unstable();
    disks.dedup();
    Ok(disks)
}

fn letter_of(path: &str) -> Option<char> {
    let mut letters = path.chars();
    let letter = letters.next().filter(char::is_ascii_alphabetic)?;
    (letters.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

/// The drives with a page file that is in use.
fn pagefile_drives() -> Vec<char> {
    let key = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
    let files = windows_registry::LOCAL_MACHINE
        .open(key)
        .and_then(|key| key.get_multi_string("ExistingPageFiles"));
    // Windows writes them as `\??\C:\pagefile.sys`.
    let letter = |file: &String| letter_of(file.strip_prefix(r"\??\").unwrap_or(file));
    let files = files.unwrap_or_default();
    files.iter().filter_map(letter).collect()
}

/// Only where a full drive slows the whole PC down. A question for the others could wake a disk.
fn space() -> Result<Vec<RawSpace>, Why> {
    let mut letters = pagefile_drives();
    letters.extend(letter_of(windows_folder()));
    letters.sort_unstable();
    letters.dedup();
    let space = |letter| {
        let space = Sig::from(drive_space(letter));
        RawSpace {
            letter,
            free: space.map(|(free, _)| free),
            total: space.map(|(_, total)| total),
        }
    };
    Ok(letters.into_iter().map(space).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_lies_on_a_disk_with_free_space() {
        let volumes = map(&[]).unwrap();
        let windows = volumes.iter().find(|volume| volume.windows).unwrap();
        assert!(!windows.disks.is_empty());
        let space = space().unwrap();
        let space = space.iter().find(|one| one.letter == windows.letter);
        let space = space.unwrap();
        assert!(space.free.value() <= space.total.value());
        assert!(*space.total.value().unwrap() > 1 << 30);
    }

    #[test]
    fn a_path_without_a_letter_has_no_drive() {
        assert_eq!(letter_of(r"c:\Windows"), Some('C'));
        assert_eq!(letter_of(r"\\server\share"), None);
        assert_eq!(letter_of(""), None);
    }
}
