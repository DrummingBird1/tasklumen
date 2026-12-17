//! For drivers: disks, network adapters, graphics cards and performance counters.

use super::{Handle, OrWhy, text, why, wide};
use crate::nt::{Block, bytes};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING,
            QueryDosDeviceW,
        },
        System::{
            IO::DeviceIoControl,
            Power::GetDevicePowerState,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
        },
    },
    core::{BOOL, Error, PCWSTR},
};

/// A disk or a drive, opened without the right to read or write anything on it. That is enough to
/// ask its driver.
#[derive(Debug)]
pub(crate) struct Device(Handle);

impl Device {
    /// Such as `\\.\PhysicalDrive0` or `\\.\C:`.
    pub(crate) fn open(path: &str) -> Result<Self, Why> {
        let path = wide(path);
        // SAFETY: the path ends with a zero and lives as long as the call. The new handle belongs
        // to nobody yet.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES::default(),
                None,
            )
            .map(|handle| Handle::own(handle))
        };
        handle.or_why().map(Self)
    }

    /// Asks the driver, and shows `read` the answer. If there is more than `room` can hold, `read`
    /// gets only the beginning.
    pub(crate) fn ask<T>(
        &self,
        code: u32,
        question: &[u32],
        room: &mut [u64],
        read: impl FnOnce(Block<'_>) -> Option<T>,
    ) -> Result<T, Why> {
        let size = |size: usize| u32::try_from(size).unwrap_or(u32::MAX);
        let mut length = 0;
        // SAFETY: the driver reads the question and writes no more than the room holds. Every
        // content is good for a list of numbers.
        let asked = unsafe {
            DeviceIoControl(
                self.0.raw(),
                code,
                (!question.is_empty()).then_some(question.as_ptr().cast()),
                size(size_of_val(question)),
                Some(room.as_mut_ptr().cast()),
                size(size_of_val(room)),
                Some(&mut length),
                None,
            )
        };
        if !matches!(&asked, Err(error) if error.code() == ERROR_MORE_DATA.to_hresult()) {
            asked.or_why()?;
        }
        let answer = bytes(room).get(..length as usize).unwrap_or_default();
        read(Block::new(answer)).ok_or(Why::SourceFailed)
    }

    /// `false`: it sleeps to save power, or it has to wake up first. This question does not wake it.
    pub(crate) fn is_on(&self) -> Result<bool, Why> {
        let mut on = BOOL::default();
        // SAFETY: the handle is open, and Windows writes one value.
        unsafe { GetDevicePowerState(self.0.raw(), &mut on) }.or_why()?;
        Ok(on.as_bool())
    }
}

/// The names of all devices in this session, such as `PhysicalDrive0`.
pub(crate) fn device_names() -> Result<Vec<String>, Why> {
    const LIMIT: usize = 1 << 22;
    let mut room = vec![0; 32 * 1024];
    loop {
        // SAFETY: Windows writes no more than the room holds.
        let length = unsafe { QueryDosDeviceW(PCWSTR::null(), Some(&mut room)) };
        if length > 0 {
            let names = room.split(|unit| *unit == 0);
            return Ok(names.filter(|name| !name.is_empty()).map(text).collect());
        }
        let error = Error::from_thread();
        if error.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() || room.len() >= LIMIT {
            return Err(why(&error));
        }
        room = vec![0; room.len().saturating_mul(2)];
    }
}

/// The letters of the drives on this PC, without network drives and optical ones. `true`: its medium
/// can be taken out.
pub(crate) fn drives() -> Vec<(char, bool)> {
    // SAFETY: the function has no conditions.
    let letters = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(place, _)| letters >> place & 1 == 1)
        .filter_map(|(_, letter)| {
            let root = wide(&format!(r"{letter}:\"));
            // SAFETY: the path ends with a zero and lives as long as the call.
            match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
                DRIVE_FIXED | DRIVE_RAMDISK => Some((letter, false)),
                DRIVE_REMOVABLE => Some((letter, true)),
                _ => None,
            }
        })
        .collect()
}

/// How many bytes this user can still write on the drive, and how many it has for this user.
pub(crate) fn drive_space(letter: char) -> Result<(u64, u64), Why> {
    let root = wide(&format!(r"{letter}:\"));
    let (mut free, mut total) = (0, 0);
    // SAFETY: the path ends with a zero, and Windows writes two numbers.
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(root.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .or_why()?;
    Ok((free, total))
}
