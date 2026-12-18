//! The version of Windows and the kind of PC.

use tasklumen_core::model::Arch;
use windows::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::System::{
        SystemInformation::{
            IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_ARMNT,
            IMAGE_FILE_MACHINE_I386, OSVERSIONINFOW,
        },
        Threading::{
            ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetCurrentProcess, IsWow64Process2,
        },
    },
};

/// The build, such as 26200. Every version of Windows 10 and 11 has another one.
pub(crate) fn os_build() -> u32 {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: `version` says how long it is. The function never fails.
    let _ = unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

/// The part of the version after the build. Every monthly update raises it. 0 if it is not known.
pub(crate) fn os_revision() -> u32 {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_u32("UBR"))
        .unwrap_or_default()
}

/// Of Windows, also if this program was made for another one and is translated.
pub(crate) fn architecture() -> Arch {
    let [mut own, mut native] = [IMAGE_FILE_MACHINE::default(); 2];
    // SAFETY: the handle always means the calling process, and Windows writes two numbers.
    let known = unsafe { IsWow64Process2(GetCurrentProcess(), &mut own, Some(&mut native)) };
    match native {
        IMAGE_FILE_MACHINE_ARM64 => Arch::Arm64,
        IMAGE_FILE_MACHINE_ARMNT => Arch::Arm32,
        IMAGE_FILE_MACHINE_I386 => Arch::X86,
        _ if known.is_err() && cfg!(target_arch = "aarch64") => Arch::Arm64,
        _ => Arch::X64,
    }
}

/// Logical processors of all groups that are in use.
pub(crate) fn logical_processors() -> u32 {
    // SAFETY: the function has no conditions.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn this_pc_is_one_that_is_supported() {
        // Windows 10 22H2 is the oldest one.
        assert!(os_build() >= 19_045, "{}", os_build());
        assert!(matches!(architecture(), Arch::X64 | Arch::Arm64));
        // The other number counts only those that this process may use.
        let usable = thread::available_parallelism().unwrap().get();
        assert!(logical_processors() as usize >= usable);
    }
}
