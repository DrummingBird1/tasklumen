//! Paths, and what lies behind them.

use super::{Handle, text, wide};
use crate::nt::{Block, bytes};
use windows::{
    Win32::{
        Foundation::{
            ERROR_INVALID_DATA, ERROR_INVALID_FUNCTION, ERROR_INVALID_NAME,
            ERROR_INVALID_PARAMETER, ERROR_NOT_A_REPARSE_POINT, ERROR_NOT_SUPPORTED, HANDLE,
            WIN32_ERROR,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_NAME_OPENED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS, GetDriveTypeW,
            GetFinalPathNameByHandleW, GetFullPathNameW, GetVolumePathNamesForVolumeNameW,
            OPEN_EXISTING, QueryDosDeviceW,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::FSCTL_GET_REPARSE_POINT,
            SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK},
            WindowsProgramming::{
                DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
            },
        },
    },
    core::{Error, PCWSTR, Result},
};

/// No path in Windows is longer, in units of 2 bytes.
const LONGEST: usize = 32 * 1024;

/// The whole path that Windows makes of this text. It only looks at the text, and opens nothing.
pub(crate) fn full_path(path: &str) -> Result<String> {
    // Windows would stop there, and the rest would be missing.
    if path.contains('\0') {
        return Err(ERROR_INVALID_NAME.into());
    }
    let path = wide(path);
    // SAFETY: the path ends with a zero and lives as long as the call. Windows writes no more than
    // the buffer holds.
    written(|buffer| unsafe { GetFullPathNameW(PCWSTR(path.as_ptr()), Some(buffer), None) })
}

/// What this letter stands for, such as `\Device\HarddiskVolume3`, or `\??\C:\Folder` after `subst`.
pub(crate) fn device_of(letter: char) -> Result<String> {
    let name = wide(&format!("{letter}:"));
    let mut room = [0; 1024];
    // SAFETY: the name ends with a zero. Windows writes no more than the buffer holds.
    let length = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut room)) };
    if length == 0 {
        return Err(Error::from_thread());
    }
    // There can be more than one. The first one counts.
    Ok(text(&room))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriveKind {
    Local,
    Network,
    Missing,
}

pub(crate) fn drive_kind(letter: char) -> DriveKind {
    let root = wide(&format!(r"{letter}:\"));
    // SAFETY: the path ends with a zero and lives as long as the call.
    match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK => DriveKind::Local,
        DRIVE_REMOTE => DriveKind::Network,
        _ => DriveKind::Missing,
    }
}

/// The root of a drive with this volume, such as `D:\`. `volume` looks like `Volume{…}`.
pub(crate) fn letter_of_volume(volume: &str) -> Result<Option<String>> {
    let name = wide(&format!(r"\\?\{volume}\"));
    let mut room = vec![0; LONGEST];
    let mut length = 0;
    // SAFETY: the name ends with a zero. Windows writes no more than the buffer holds, and one
    // number.
    unsafe {
        GetVolumePathNamesForVolumeNameW(PCWSTR(name.as_ptr()), Some(&mut room), &mut length)
    }?;
    let names = room.split(|unit| *unit == 0).map(text);
    Ok(names
        .take_while(|name| !name.is_empty())
        .find(|name| name.len() == 3))
}

/// A file or folder, opened only to ask about it. A link is opened itself, and not what it points
/// to.
#[derive(Debug)]
pub(crate) struct Look(Handle);

/// Where a link points to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    /// As Windows follows it, which is not always what a program shows.
    pub(crate) target: String,
    /// It counts from the folder that contains the link.
    pub(crate) relative: bool,
}

impl Look {
    /// `path` is a whole path on a drive of this PC.
    pub(crate) fn open(path: &str) -> Result<Self> {
        // With this prefix, a path can also be longer than 260 characters.
        let path = wide(&format!(r"\\?\{path}"));
        // SAFETY: the path ends with a zero and lives as long as the call. The new handle belongs
        // to nobody yet.
        let handle = unsafe {
            Handle::own(CreateFileW(
                PCWSTR(path.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )?)
        };
        Ok(Self(handle))
    }

    /// `None`: it is no link. Files that are in a cloud, for example, are none.
    pub(crate) fn link(&self) -> Result<Option<Link>> {
        const NO_LINK: [WIN32_ERROR; 4] = [
            ERROR_NOT_A_REPARSE_POINT,
            // The file system has no links.
            ERROR_INVALID_FUNCTION,
            ERROR_INVALID_PARAMETER,
            ERROR_NOT_SUPPORTED,
        ];
        /// Windows allows no longer one.
        const ROOM: usize = 16 * 1024;
        let mut room = [0_u64; ROOM / 8];
        let mut length = 0;
        // SAFETY: the handle is open. Windows writes no more than the room holds, and one number.
        let asked = unsafe {
            DeviceIoControl(
                self.raw(),
                FSCTL_GET_REPARSE_POINT,
                None,
                0,
                Some(room.as_mut_ptr().cast()),
                ROOM as u32,
                Some(&mut length),
                None,
            )
        };
        if let Err(error) = asked {
            let none = NO_LINK.iter().any(|no| error.code() == no.to_hresult());
            return if none { Ok(None) } else { Err(error) };
        }
        let data = bytes(&room).get(..length as usize).unwrap_or_default();
        link_in(Block::new(data)).ok_or_else(|| ERROR_INVALID_DATA.into())
    }

    /// The path as Windows knows it, such as `\\?\C:\Folder\File.txt`.
    pub(crate) fn path(&self) -> Result<String> {
        let ask = |flags: GETFINALPATHNAMEBYHANDLE_FLAGS| {
            // SAFETY: the handle is open. Windows writes no more than the buffer holds.
            written(|buffer| unsafe { GetFinalPathNameByHandleW(self.raw(), buffer, flags) })
        };
        // For the path with its long names, every folder above must be readable.
        ask(GETFINALPATHNAMEBYHANDLE_FLAGS(0)).or_else(|_| ask(FILE_NAME_OPENED))
    }

    /// Valid only as long as `self` lives.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }
}

/// The outer `None`: it makes no sense. The inner one: it is something else than a link.
fn link_in(data: Block<'_>) -> Option<Option<Link>> {
    const RELATIVE: u32 = 1;
    let (names, relative) = match data.u32(0)? {
        IO_REPARSE_TAG_SYMLINK => (20, data.u32(16)? & RELATIVE != 0),
        IO_REPARSE_TAG_MOUNT_POINT => (16, false),
        _ => return Some(None),
    };
    let (place, length) = (data.u16(8)?, data.u16(10)?);
    let target = data
        .rest(names)?
        .rest(place.into())?
        .text_at_start(length.into())?;
    Some(Some(Link { target, relative }))
}

/// For functions that write text and return its length, or the size that they need.
pub(super) fn written(mut write: impl FnMut(&mut [u16]) -> u32) -> Result<String> {
    let mut room = vec![0; 512];
    loop {
        let length = write(&mut room) as usize;
        if length == 0 {
            return Err(Error::from_thread());
        }
        if let Some(units) = room.get(..length) {
            return Ok(text(units));
        }
        if length > LONGEST || length <= room.len() {
            return Err(ERROR_INVALID_NAME.into());
        }
        room.resize(length, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{system_folder, windows_folder};

    #[test]
    fn a_path_is_only_text() {
        assert_eq!(full_path(r"C:\a\.\b\..\c").unwrap(), r"C:\a\c");
        assert_eq!(full_path("C:/a/b").unwrap(), r"C:\a\b");
        assert_eq!(full_path("//server/share/x").unwrap(), r"\\server\share\x");
        let long = format!(r"C:\{}", "long\\".repeat(1000));
        assert_eq!(full_path(&long).unwrap(), long);
        assert!(full_path("C:\\a\0b").is_err());
        assert!(full_path("").is_err());
    }

    #[test]
    fn the_drive_of_windows_is_a_local_one() {
        let letter = windows_folder().chars().next().unwrap();
        assert!(device_of(letter).unwrap().starts_with(r"\Device\"));
        assert_eq!(drive_kind(letter), DriveKind::Local);
    }

    #[test]
    fn the_system_folder_is_no_link_and_has_its_path() {
        let look = Look::open(system_folder()).unwrap();
        assert_eq!(look.link().unwrap(), None);
        let path = look.path().unwrap();
        let expected = format!(r"\\?\{}", system_folder());
        assert!(path.eq_ignore_ascii_case(&expected), "{path}");
        assert!(Look::open(r"C:\Tasklumen is not here").is_err());
    }

    fn reparse(tag: u32, flags: Option<u32>, substitute: &str, print: &str) -> Vec<u8> {
        let units =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let (substitute, print) = (units(substitute), units(print));
        let mut data = tag.to_le_bytes().to_vec();
        data.extend([0; 4]);
        // What is shown comes first here, so that a mistake with the places would be seen.
        for number in [print.len(), substitute.len(), 0, print.len()] {
            data.extend((number as u16).to_le_bytes());
        }
        data.extend(flags.into_iter().flat_map(u32::to_le_bytes));
        data.extend(print);
        data.extend(substitute);
        data
    }

    #[test]
    fn only_what_windows_follows_counts() {
        let read = |data: &[u8]| link_in(Block::new(data));
        let target = r"\??\UNC\server\share";
        let link = |relative| {
            Some(Some(Link {
                target: target.into(),
                relative,
            }))
        };
        let shown = r"C:\Harmless";
        let symlink = reparse(IO_REPARSE_TAG_SYMLINK, Some(0), target, shown);
        assert_eq!(read(&symlink), link(false));
        let relative = reparse(IO_REPARSE_TAG_SYMLINK, Some(1), target, shown);
        assert_eq!(read(&relative), link(true));
        let mount = reparse(IO_REPARSE_TAG_MOUNT_POINT, None, target, shown);
        assert_eq!(read(&mount), link(false));
        assert_eq!(read(&reparse(0x9000_001A, None, target, shown)), Some(None));
        assert_eq!(read(&mount[..mount.len() - 1]), None);
        assert_eq!(read(&[]), None);
    }
}
