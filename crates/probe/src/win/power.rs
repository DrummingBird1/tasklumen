//! Battery, and the speed that the power management allows.

use super::OrWhy;
use tasklumen_core::model::Why;
use windows::Win32::System::{
    Power::{
        CallNtPowerInformation, GetSystemPowerStatus, PROCESSOR_POWER_INFORMATION,
        ProcessorInformation, SYSTEM_POWER_STATUS,
    },
    Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount},
};

pub(crate) fn supply() -> Result<SYSTEM_POWER_STATUS, Why> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: Windows fills in one structure.
    unsafe { GetSystemPowerStatus(&mut status) }.or_why()?;
    Ok(status)
}

/// One entry for each logical processor. With more than 64 of them, Windows answers only for some.
pub(crate) fn processors() -> Result<Vec<PROCESSOR_POWER_INFORMATION>, Why> {
    // SAFETY: the function has no conditions.
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    let mut all = vec![PROCESSOR_POWER_INFORMATION::default(); count as usize];
    let room = u32::try_from(size_of_val(all.as_slice())).map_err(|_| Why::SourceFailed)?;
    // SAFETY: Windows writes no more than `room` bytes, and this is the structure that it writes for
    // each processor.
    let asked = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(all.as_mut_ptr().cast()),
            room,
        )
    };
    asked.or_why()?;
    all.retain(|one| one.MaxMhz > 0);
    Ok(all)
}
