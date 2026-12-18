//! What the processor and the firmware say about themselves.

use super::OrWhy;
use crate::nt::bytes_mut;
use std::ptr::null_mut;
use tasklumen_core::model::Why;
use windows::Win32::System::{
    SystemInformation::{
        GetLogicalProcessorInformationEx, GetPhysicallyInstalledSystemMemory,
        GetSystemFirmwareTable, RSMB, RelationAll,
    },
    Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED},
};

const WORD: usize = size_of::<u64>();
/// Both tables have a few thousand bytes. A mistake must not take all the memory of the PC.
const LIMIT: u32 = 16 << 20;

/// The memory that is built in, in bytes.
pub(crate) fn installed_memory() -> Result<u64, Why> {
    let mut kib = 0;
    // SAFETY: Windows writes one number.
    unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) }.or_why()?;
    Ok(kib.saturating_mul(1024))
}

/// Whether the processor can run virtual machines. Windows also says no when virtual machines are
/// in use already.
pub(crate) fn virtualization_is_free() -> bool {
    // SAFETY: the function has no conditions.
    unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool()
}

/// Cores, sockets and caches, as a list of `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX`.
pub(crate) fn processor_parts() -> Result<(Vec<u64>, usize), Why> {
    let mut length = 0;
    // SAFETY: without room Windows writes only the length. It always calls that an error.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut length) };
    let mut room = room(length)?;
    // SAFETY: Windows writes no more than `length` bytes, and the room holds them.
    unsafe {
        let start = if room.is_empty() {
            null_mut()
        } else {
            room.as_mut_ptr()
        };
        GetLogicalProcessorInformationEx(RelationAll, Some(start.cast()), &mut length)
    }
    .or_why()?;
    Ok((room, length as usize))
}

/// The table that the firmware wrote about the PC (SMBIOS), with the 8 bytes that Windows puts in
/// front of it.
pub(crate) fn firmware_table() -> Result<(Vec<u64>, usize), Why> {
    // SAFETY: without room Windows only says how much it needs.
    let length = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut room = room(length)?;
    // SAFETY: Windows writes no more than the room holds.
    let written = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(bytes_mut(&mut room))) };
    if written == 0 || written as usize > size_of_val(room.as_slice()) {
        return Err(Why::SourceFailed);
    }
    Ok((room, written as usize))
}

/// `NotSupported` if there is nothing to read.
fn room(length: u32) -> Result<Vec<u64>, Why> {
    match length {
        0 => Err(Why::NotSupported),
        1..=LIMIT => Ok(vec![0; (length as usize).div_ceil(WORD)]),
        _ => Err(Why::SourceFailed),
    }
}
