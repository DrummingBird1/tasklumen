//! Opens a file whose path comes from somebody without administrator rights.
//!
//! As soon as anybody opens a path to another PC, Windows sends his password there in an encrypted
//! form. So the way to the file is walked folder by folder, and each folder is opened before
//! somebody looks at what it is. Nobody can put a link in the place of a folder that was looked at
//! already: the next step starts from the open folder and not from its name.

use super::OpenError;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::{ptr, result};
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::file::is_plain;
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::wide::{Wide, from_units};
use windows::Wdk::Storage::FileSystem::{
    FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    NTCREATEFILE_CREATE_DISPOSITION, NTCREATEFILE_CREATE_OPTIONS, SYMLINK_FLAG_RELATIVE,
};
use windows::Win32::Foundation::{
    ERROR_FILENAME_EXCED_RANGE, ERROR_INVALID_NAME, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE,
    OBJ_DONT_REPARSE, OBJECT_ATTRIBUTE_FLAGS, RtlNtStatusToDosError, UNICODE_STRING, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo,
    GetDriveTypeW, GetFileInformationByHandleEx, GetVolumePathNamesForVolumeNameW, QueryDosDeviceW,
    SYNCHRONIZE,
};
use windows::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};
use windows::Win32::System::Ioctl::FSCTL_GET_REPARSE_POINT;
use windows::Win32::System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::core::PWSTR;

const WHAT: &str = "open a package";

/// As many links as the way to a file may have.
const MAX_LINKS: usize = 8;

/// Opens a plain file on a disk that is built into this PC. While it is open, nobody can change it.
pub(super) fn open(path: &Path) -> result::Result<File, OpenError> {
    // This only works with the text.
    let mut path = std::path::absolute(path).context(WHAT)?;
    for _ in 0..=MAX_LINKS {
        match walk(&path)? {
            Way::File(file) => return Ok(file),
            Way::Link(target) => path = std::path::absolute(target).context(WHAT)?,
        }
    }
    Err(OpenError::NotLocal)
}

enum Way {
    File(File),
    /// Where the file is if the first link on the way is followed.
    Link(PathBuf),
}

fn walk(path: &Path) -> result::Result<Way, OpenError> {
    let (drive, mut names) = split(path).ok_or(OpenError::NotLocal)?;
    let file = names.pop().ok_or(OpenError::NotLocal)?;
    let device = device_of(&drive)?;
    let mut way = PathBuf::from(format!(r"{drive}\"));
    let mut names = names.into_iter();
    if device.starts_with(LINK_PREFIX) {
        // A letter that stands for a folder, from the command `subst`.
        let target = resolve(&device, false, &way).ok_or(OpenError::NotLocal)?;
        return Ok(Way::Link(
            target.join(names.collect::<PathBuf>()).join(file),
        ));
    }
    if !is_built_in(&device)? {
        return Err(OpenError::NotLocal);
    }
    let mut folder = open_folder(None, OsStr::new(&format!(r"{device}\")))?;
    while let Some(name) = names.next() {
        folder = open_folder(Some(&folder), &name)?;
        if let Some((target, relative)) = read_link(&folder)? {
            let target = resolve(&target, relative, &way).ok_or(OpenError::NotLocal)?;
            return Ok(Way::Link(
                target.join(names.collect::<PathBuf>()).join(file),
            ));
        }
        way.push(name);
    }
    let file = open_below(Some(&folder), &file, FILE_GENERIC_READ, FILE_SHARE_READ)?;
    // No link, however harmless, and no folder.
    if !is_plain(&file)? {
        return Err(WinError::new(WHAT, ERROR_INVALID_NAME).into());
    }
    Ok(Way::File(file))
}

/// `C:\a\b` is the drive `C:` with the names `a` and `b`. `None`: the path leads to another PC or
/// to a device, or to a hidden part of a file.
fn split(path: &Path) -> Option<(String, Vec<OsString>)> {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return None;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let names = parts.map(|part| match part {
        Component::Normal(name) if !name.as_encoded_bytes().contains(&b':') => {
            Some(name.to_owned())
        }
        _ => None,
    });
    Some((
        format!("{}:", char::from(letter)),
        names.collect::<Option<_>>()?,
    ))
}

/// What a drive stands for, such as `\Device\HarddiskVolume3`, or `\??\C:\a` for one that is a
/// folder of another drive.
fn device_of(drive: &str) -> Result<String> {
    let mut target = [0; 1024];
    let drive = Wide::new(drive)?;
    // SAFETY: the name ends with a 0, and the function gets the length of the buffer.
    let length = unsafe { QueryDosDeviceW(drive.pcwstr(), Some(&mut target)) };
    if length == 0 {
        return Err(WinError::last(WHAT));
    }
    // The first one of several counts.
    Ok(from_units(&target).to_string_lossy().into_owned())
}

/// Whether this is a disk inside this PC. Network drives have a name with several parts, such as
/// `\Device\LanmanRedirector\;Z:1\server\share`, and nobody may open them to ask.
fn is_built_in(device: &str) -> Result<bool> {
    let name = device.strip_prefix(r"\Device\").unwrap_or_default();
    if name.is_empty() || name.contains(['\\', '/']) {
        return Ok(false);
    }
    let root = Wide::new(format!(r"\\?\GLOBALROOT{device}\"))?;
    // SAFETY: the name ends with a 0.
    Ok(unsafe { GetDriveTypeW(root.pcwstr()) } == DRIVE_FIXED)
}

/// How a link names a drive.
const LINK_PREFIX: &str = r"\??\";

/// The path to which a link leads. `None`: not to a drive with a letter.
fn resolve(target: &str, relative: bool, folder: &Path) -> Option<PathBuf> {
    let path = if relative {
        folder.join(target)
    } else {
        let target = target.strip_prefix(LINK_PREFIX)?;
        match target.split_once('\\') {
            Some((volume, rest)) if volume.starts_with("Volume{") => letter_of(volume)?.join(rest),
            _ => PathBuf::from(target),
        }
    };
    // Otherwise the folder in which this program was started would count.
    path.is_absolute().then_some(path)
}

/// The drive, such as `C:\`, with the volume `Volume{...}`.
fn letter_of(volume: &str) -> Option<PathBuf> {
    let volume = Wide::new(format!(r"\\?\{volume}\")).ok()?;
    let mut names = [0; 1024];
    let mut length = 0;
    // SAFETY: the name ends with a 0, the function gets the length of the buffer, and `length`
    // outlives the call.
    unsafe { GetVolumePathNamesForVolumeNameW(volume.pcwstr(), Some(&mut names), &raw mut length) }
        .ok()?;
    // A volume may also have folders as names. They are longer.
    let mut names = names.split(|unit| *unit == 0);
    names
        .find(|name| name.len() == 3)
        .map(|name| from_units(name).into())
}

fn open_folder(above: Option<&File>, name: &OsStr) -> Result<File> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    open_below(above, name, FILE_READ_ATTRIBUTES | SYNCHRONIZE, share)
}

/// Opens a file or a folder by its name in an open folder. It is opened itself if it is a link, and
/// Windows follows no link on the way to it: not even if `above` has become one in the meantime.
fn open_below(
    above: Option<&File>,
    name: &OsStr,
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
) -> Result<File> {
    let mut units: Vec<u16> = name.encode_wide().collect();
    let length = u16::try_from(size_of_val(units.as_slice()))
        .map_err(|_| WinError::new(WHAT, ERROR_FILENAME_EXCED_RANGE))?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: PWSTR(units.as_mut_ptr()),
    };
    let attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        above: above.map(raw).unwrap_or_default(),
        name: &raw const name,
        flags: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: ptr::null(),
        quality: ptr::null(),
    };
    let mut file = HANDLE::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the types are those of Microsoft's documentation. The name, the open folder and both
    // results outlive the call. With these options and SYNCHRONIZE the call ends only when the file
    // is open. Without a size and without extended attributes null is allowed.
    let result = unsafe {
        NtCreateFile(
            &raw mut file,
            access,
            &raw const attributes,
            &raw mut status,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            FILE_OPEN,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if result.is_err() {
        // SAFETY: translates one number into another one.
        let code = unsafe { RtlNtStatusToDosError(result) };
        return Err(WinError::new(WHAT, WIN32_ERROR(code)));
    }
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    Ok(File::from(unsafe { own(file, WHAT) }?))
}

/// `OBJECT_ATTRIBUTES`. The crate `windows` has it and the function below only for drivers, behind
/// a feature that this crate does not turn on.
#[repr(C)]
struct ObjectAttributes {
    length: u32,
    above: HANDLE,
    name: *const UNICODE_STRING,
    flags: OBJECT_ATTRIBUTE_FLAGS,
    security: *const c_void,
    quality: *const c_void,
}

// CreateFileW cannot start from an open folder.
windows::core::link!("ntdll.dll" "system" fn NtCreateFile(
    file: *mut HANDLE,
    access: FILE_ACCESS_RIGHTS,
    attributes: *const ObjectAttributes,
    status: *mut IO_STATUS_BLOCK,
    size: *const i64,
    traits: FILE_FLAGS_AND_ATTRIBUTES,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    options: NTCREATEFILE_CREATE_OPTIONS,
    extended: *const c_void,
    extended_length: u32
) -> NTSTATUS);

/// The target of a link, and whether it is meant from the folder in which the link is.
type Link = (String, bool);

/// `None`: this is no link. One of an unknown kind is an error.
fn read_link(folder: &File) -> result::Result<Option<Link>, OpenError> {
    let mut found = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the folder is open during the call. The structure belongs to this class, outlives the
    // call and consists of numbers.
    unsafe {
        GetFileInformationByHandleEx(
            raw(folder),
            FileAttributeTagInfo,
            (&raw mut found).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    }
    .context(WHAT)?;
    // Microsoft marks every kind that leads to another place with this bit. The folders of a cloud
    // service do not have it.
    let leads_elsewhere = found.ReparseTag & 0x2000_0000 != 0;
    if found.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 || !leads_elsewhere {
        return Ok(None);
    }
    // No link is longer.
    let mut data = vec![0_u8; 16 * 1024];
    let mut length = 0;
    // SAFETY: the folder is open during the call and was opened for calls that wait. The function
    // gets the length of the buffer, and both results outlive the call.
    unsafe {
        DeviceIoControl(
            raw(folder),
            FSCTL_GET_REPARSE_POINT,
            None,
            0,
            Some(data.as_mut_ptr().cast()),
            16 * 1024,
            Some(&raw mut length),
            None,
        )
    }
    .context(WHAT)?;
    data.truncate(length as usize);
    let link = parse_link(&data).ok_or(OpenError::NotLocal)?;
    Ok(Some(link))
}

/// Reads a `REPARSE_DATA_BUFFER`. Of its two names only the first one counts for Windows. The
/// other one is for people, and a program can write anything into it.
fn parse_link(data: &[u8]) -> Option<Link> {
    let number = |at: usize| Some(u16::from_le_bytes(*data.get(at..)?.first_chunk()?));
    let (offset, length) = (usize::from(number(8)?), usize::from(number(10)?));
    let (names, relative) = match u32::from_le_bytes(*data.first_chunk()?) {
        IO_REPARSE_TAG_MOUNT_POINT => (16, false),
        IO_REPARSE_TAG_SYMLINK => {
            let flags = u32::from(number(16)?);
            (20, flags & SYMLINK_FLAG_RELATIVE != 0)
        }
        _ => return None,
    };
    let name = data.get(names..)?.get(offset..)?.get(..length)?;
    let (units, rest) = name.as_chunks();
    let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    let target = String::from_utf16(&units).ok()?;
    rest.is_empty().then_some((target, relative))
}

#[cfg(test)]
mod tests;
