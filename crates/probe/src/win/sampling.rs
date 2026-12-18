//! For the list of processes, the processor and the memory.

use super::OrWhy;
use tasklumen_core::model::Why;
use windows::Win32::System::{
    ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION},
    SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    Threading::GetActiveProcessorGroupCount,
};

/// Windows puts logical processors into groups of up to 64.
pub(crate) fn processor_groups() -> u16 {
    // SAFETY: the function has no conditions.
    unsafe { GetActiveProcessorGroupCount() }.max(1)
}

/// The memory of the PC in bytes: all that Windows can use, and what is available.
pub(crate) fn memory() -> Result<(u64, u64), Why> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: `status` says how long it is.
    unsafe { GlobalMemoryStatusEx(&mut status) }.or_why()?;
    Ok((status.ullTotalPhys, status.ullAvailPhys))
}

/// In bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Commit {
    pub(crate) used: u64,
    pub(crate) limit: u64,
    pub(crate) paged_pool: u64,
    pub(crate) nonpaged_pool: u64,
}

/// The memory that Windows has promised, and what the kernel uses.
pub(crate) fn commit() -> Result<Commit, Why> {
    const SIZE: u32 = size_of::<PERFORMANCE_INFORMATION>() as u32;
    let mut info = PERFORMANCE_INFORMATION {
        cb: SIZE,
        ..PERFORMANCE_INFORMATION::default()
    };
    // SAFETY: Windows writes no more than `SIZE` bytes into `info`.
    unsafe { GetPerformanceInfo(&mut info, SIZE) }.or_why()?;
    let bytes = |pages: usize| pages.saturating_mul(info.PageSize) as u64;
    Ok(Commit {
        used: bytes(info.CommitTotal),
        limit: bytes(info.CommitLimit),
        paged_pool: bytes(info.KernelPaged),
        nonpaged_pool: bytes(info.KernelNonpaged),
    })
}
