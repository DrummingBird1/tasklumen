//! For the list of processes, the processor and the memory.

use super::Function;
use std::ffi::c_void;
use windows::{
    Wdk::System::SystemInformation::SYSTEM_INFORMATION_CLASS,
    Win32::Foundation::{NTSTATUS, STATUS_NOT_IMPLEMENTED},
};

type QueryGroup = unsafe extern "system" fn(
    SYSTEM_INFORMATION_CLASS,
    *const c_void,
    u32,
    *mut c_void,
    u32,
    *mut u32,
) -> NTSTATUS;

/// Like [`crate::nt::query`], for the processors of one group.
pub(crate) fn query_group(
    class: SYSTEM_INFORMATION_CLASS,
    group: u16,
    buffer: &mut [u64],
) -> (NTSTATUS, usize) {
    // SAFETY: this is the type of the function.
    static QUERY: Function<QueryGroup> =
        unsafe { Function::new("ntdll.dll", c"NtQuerySystemInformationEx") };
    let Ok(query) = QUERY.get() else {
        return (STATUS_NOT_IMPLEMENTED, 0);
    };
    let room = u32::try_from(size_of_val(buffer)).unwrap_or(u32::MAX);
    let mut length = 0;
    // SAFETY: the kernel reads the number of the group, and writes no more than `room` bytes, all of
    // which are in the buffer, and one number into `length`.
    let status = unsafe {
        query(
            class,
            (&raw const group).cast(),
            size_of::<u16>() as u32,
            buffer.as_mut_ptr().cast(),
            room,
            &mut length,
        )
    };
    (status, length as usize)
}
