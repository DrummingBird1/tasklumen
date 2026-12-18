//! Finds out whether the disk counters that Windows keeps for each process are right.

use super::{Collect, Entry};
use crate::{
    nt::processes::ProcessList, options::StartInfo, rounds::Turn, shared::Role, win::Clock,
};
use std::{
    fs::OpenOptions,
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use tasklumen_core::model::{
    Collector, Row, Sig, SignalSet, Why,
    raw::{RawTick, RawTransfer},
};
use windows::Win32::{
    Foundation::GENERIC_WRITE,
    Storage::FileSystem::{
        DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH,
        FILE_SHARE_DELETE,
    },
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::SelfTest,
    role: Role::Worker,
    rows: &[Row::Once],
    signals: SignalSet::EMPTY,
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::<SelfTest>::default(),
};

#[derive(Default)]
struct SelfTest {
    /// It writes only once. If that did not work, the folder is full or protected, and the next try
    /// is after the next start.
    has_written: bool,
}

impl Collect for SelfTest {
    fn collect(&mut self, turn: &Turn<'_>) {
        let Some(start) = &turn.orders().settled else {
            return;
        };
        let known = known(start, turn.shared().statics().os_build);
        turn.put(RawTick {
            disk_counters: turn.run(Collector::SelfTest, || {
                let folder = start.data_folder.as_deref();
                let folder = folder.filter(|_| !std::mem::replace(&mut self.has_written, true));
                known.map_or_else(|| test(folder), Ok)
            }),
            ..RawTick::default()
        });
    }
}

/// What an earlier test found, if it was made with this version of Windows.
fn known(start: &StartInfo, os_build: u32) -> Option<bool> {
    start
        .disk_test
        .filter(|test| test.os_build == os_build)
        .map(|test| test.right)
}

/// If Tasklumen has read something from the disk by now and the list of processes says so, that is
/// enough. Otherwise it writes a file of its own in this folder, and compares the counters with what
/// it did. `None`: it writes nothing.
fn test(folder: Option<&Path>) -> Result<bool, Why> {
    let before = match own_transfer()? {
        Some(before) if before.read > 0 => return Ok(true),
        Some(before) => before,
        // This version of Windows does not count it.
        None => return Ok(false),
    };
    let folder = folder.ok_or(Why::NotSampledYet)?;
    write_past_the_cache(folder).map_err(|error| {
        log::warn!(
            "the test of the disk counters could not write: {}",
            error.kind()
        );
        Why::SourceFailed
    })?;
    let after = own_transfer()?.unwrap_or_default();
    Ok(after.write.saturating_sub(before.write) >= SIZE as u64)
}

/// What the list of processes says about this one. `None`: it has no such numbers.
fn own_transfer() -> Result<Option<RawTransfer>, Why> {
    let list = ProcessList::default().read(Clock::Windows.now())?;
    let own = std::process::id();
    let row = list.rows.iter().find(|row| row.id.pid == own);
    match row.ok_or(Why::SourceFailed)?.disk {
        Sig::Value(transfer) => Ok(Some(transfer)),
        Sig::Unavailable(Why::NotSupported | Why::NeedsService) => Ok(None),
        Sig::Unavailable(why) => Err(why),
    }
}

const SIZE: usize = 256 << 10;

/// Writes so much to the disk itself. The file is gone as soon as it is closed, also if the program
/// ends in between.
fn write_past_the_cache(folder: &Path) -> io::Result<()> {
    /// Windows wants whole sectors at an address that a sector divides. None is longer.
    const SECTOR: usize = 4096;
    let room = vec![0xA5_u8; SIZE.saturating_add(SECTOR)];
    let start = room.as_ptr().align_offset(SECTOR);
    let data = room.get(start..).and_then(|rest| rest.get(..SIZE));
    let name = format!("disk-test-{}.tmp", std::process::id());
    let flags = FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_DELETE_ON_CLOSE;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE.0 | DELETE.0)
        .share_mode(FILE_SHARE_DELETE.0)
        .custom_flags(flags.0)
        .open(folder.join(name))?;
    file.write_all(data.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::DiskTest;

    #[test]
    fn a_new_version_of_windows_is_tested_again() {
        let start = StartInfo {
            disk_test: Some(DiskTest {
                os_build: 26_100,
                right: false,
            }),
            ..StartInfo::default()
        };
        assert_eq!(known(&start, 26_100), Some(false));
        assert_eq!(known(&start, 26_200), None);
        assert_eq!(known(&StartInfo::default(), 26_100), None);
    }

    /// Not every Windows counts it: on GitHub's x64 machine it was nothing. That is why the app
    /// tests it. The number is printed, to see what each Windows does.
    #[test]
    fn what_was_written_is_counted_or_the_test_can_say_so() {
        let folder = std::env::temp_dir();
        let before = own_transfer().unwrap().unwrap();
        write_past_the_cache(&folder).unwrap();
        let after = own_transfer().unwrap().unwrap();
        let counted = after.write.saturating_sub(before.write);
        eprintln!("written {SIZE}, counted {counted}");
        let name = format!("disk-test-{}.tmp", std::process::id());
        assert!(!folder.join(name).exists());
        // On GitHub's x64 machine Windows counted nothing at all, and the test has to say so.
        let right = before.read > 0 || counted >= SIZE as u64;
        assert_eq!(test(Some(&folder)), Ok(right));
    }

    #[test]
    fn a_folder_that_is_not_there_is_no_wrong_counter() {
        assert!(write_past_the_cache(Path::new(r"C:\Tasklumen is not here")).is_err());
    }
}
