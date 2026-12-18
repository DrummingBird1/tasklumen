//! For questions, and for the check before something is done to a process.

use super::{OrWhy, Process, text, why};
use crate::nt::{Block, bytes};
use std::ptr::null;
use tasklumen_core::model::{Arch, DpiAwareness, Why};
use windows::{
    Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS},
    Win32::{
        Foundation::{
            ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_INVALID_SID, ERROR_NONE_MAPPED,
            ERROR_SUCCESS, GetLastError, STATUS_INFO_LENGTH_MISMATCH, SetLastError,
        },
        Security::{LookupAccountSidW, PSID, SID_NAME_USE},
        System::{
            SystemInformation::{
                IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
                IMAGE_FILE_MACHINE_ARMNT, IMAGE_FILE_MACHINE_I386, IMAGE_FILE_MACHINE_UNKNOWN,
            },
            Threading::{
                GET_GUI_RESOURCES_FLAGS, GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources,
                GetProcessInformation, GetProcessMitigationPolicy, IsWow64Process2,
                PROCESS_INFORMATION_CLASS, PROCESS_MACHINE_INFORMATION, PROCESS_MITIGATION_POLICY,
                PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                PROCESS_POWER_THROTTLING_STATE, PROCESS_PROTECTION_LEVEL_INFORMATION,
                PROTECTION_LEVEL_NONE, ProcessControlFlowGuardPolicy, ProcessDEPPolicy,
                ProcessMachineTypeInfo, ProcessPowerThrottling, ProcessProtectionLevelInfo,
                ProcessUserShadowStackPolicy,
            },
        },
        UI::HiDpi::{
            AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            DPI_AWARENESS_CONTEXT_UNAWARE, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
            GetDpiAwarenessContextForProcess,
        },
    },
    core::{Error, PCWSTR, PWSTR, Result},
};

/// Things that protect a process from attacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shield {
    /// Data execution prevention.
    Dep,
    ControlFlowGuard,
    ShadowStack,
}

impl Process {
    /// For the limited right, like everything here where nothing else is said.
    pub(crate) fn command_line(&self) -> core::result::Result<String, Why> {
        /// Microsoft gives it this name: `ProcessCommandLineInformation`.
        const COMMAND_LINE: PROCESSINFOCLASS = PROCESSINFOCLASS(60);
        /// The length is a number of 16 bits, and a little comes before the text.
        const LONGEST: usize = (64 << 10) + 64;
        let mut room = vec![0_u64; 1024 / 8];
        loop {
            let mut length = 0;
            // SAFETY: the handle is open. Windows writes no more than the room holds, and one
            // number.
            let status = unsafe {
                NtQueryInformationProcess(
                    self.raw(),
                    COMMAND_LINE,
                    room.as_mut_ptr().cast(),
                    size_of_val(room.as_slice()) as u32,
                    &mut length,
                )
            };
            let wanted = (length as usize).min(LONGEST);
            if status == STATUS_INFO_LENGTH_MISMATCH && wanted > size_of_val(room.as_slice()) {
                room = vec![0; wanted.div_ceil(8)];
                continue;
            }
            status.or_why()?;
            let all = Block::new(bytes(&room));
            let words = || all.text(all.u64(8)?, all.u16(0)?.into());
            return words().ok_or(Why::SourceFailed);
        }
    }

    /// Handles for drawing, and those for windows and menus. It needs the full right to ask, and
    /// works only in the same session.
    pub(crate) fn gdi_objects(&self) -> Result<u32> {
        self.gui(GR_GDIOBJECTS)
    }

    /// See [`Self::gdi_objects`].
    pub(crate) fn user_objects(&self) -> Result<u32> {
        self.gui(GR_USEROBJECTS)
    }

    fn gui(&self, kind: GET_GUI_RESOURCES_FLAGS) -> Result<u32> {
        // SAFETY: the handle is open. Nothing comes between the calls, so the number of the error
        // is about this one.
        let (count, error) = unsafe {
            SetLastError(ERROR_SUCCESS);
            (GetGuiResources(self.raw(), kind), GetLastError())
        };
        if count == 0 {
            // Without an error, it has none.
            error.ok()?;
        }
        Ok(count)
    }

    pub(crate) fn architecture(&self) -> Result<Arch> {
        let mut info = PROCESS_MACHINE_INFORMATION::default();
        // SAFETY: this is the structure for this question.
        let machine = match unsafe { self.ask(ProcessMachineTypeInfo, &mut info) } {
            Ok(()) => info.ProcessMachine,
            // Before Windows 11. There, 64-bit programs are always of the same kind as Windows.
            Err(_) => {
                let [mut own, mut windows] = [IMAGE_FILE_MACHINE::default(); 2];
                // SAFETY: the handle is open, and Windows writes two numbers.
                unsafe { IsWow64Process2(self.raw(), &mut own, Some(&mut windows)) }?;
                if own == IMAGE_FILE_MACHINE_UNKNOWN {
                    windows
                } else {
                    own
                }
            }
        };
        arch_of(machine).ok_or_else(|| ERROR_INVALID_DATA.into())
    }

    /// It needs the full right to ask.
    pub(crate) fn has(&self, shield: Shield) -> Result<bool> {
        let (policy, size) = match shield {
            // For the others, Windows does not let anybody switch it off.
            Shield::Dep if !matches!(self.architecture()?, Arch::X86) => return Ok(true),
            Shield::Dep => (ProcessDEPPolicy, 8),
            Shield::ControlFlowGuard => (ProcessControlFlowGuardPolicy, 4),
            Shield::ShadowStack => (ProcessUserShadowStackPolicy, 4),
        };
        self.policy(policy, size)
    }

    /// In all of them, the first bit says whether it is on.
    fn policy(&self, policy: PROCESS_MITIGATION_POLICY, size: usize) -> Result<bool> {
        let mut flags = [0_u32; 2];
        let size = size.min(size_of_val(&flags));
        // SAFETY: the handle is open. Windows writes `size` bytes, for which there is room.
        unsafe { GetProcessMitigationPolicy(self.raw(), policy, flags.as_mut_ptr().cast(), size) }?;
        let [flags, _] = flags;
        Ok(flags & 1 != 0)
    }

    pub(crate) fn dpi(&self) -> Result<DpiAwareness> {
        const KINDS: [(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
            DpiAwareness,
        ); 5] = [
            (DPI_AWARENESS_CONTEXT_UNAWARE, DpiAwareness::Unaware),
            (DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, DpiAwareness::System),
            (
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
                DpiAwareness::PerMonitor,
            ),
            (
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                DpiAwareness::PerMonitorV2,
            ),
            (
                DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
                DpiAwareness::UnawareScaled,
            ),
        ];
        // SAFETY: the handle is open.
        let context = unsafe { GetDpiAwarenessContextForProcess(self.raw()) };
        if context.0.is_null() {
            return Err(Error::from_thread());
        }
        KINDS
            .into_iter()
            // SAFETY: both are values for this function.
            .find(|(kind, _)| unsafe { AreDpiAwarenessContextsEqual(context, *kind) }.as_bool())
            .map(|(_, awareness)| awareness)
            .ok_or_else(|| ERROR_INVALID_DATA.into())
    }

    /// Windows lets it work more slowly to save power.
    pub(crate) fn is_throttled(&self) -> Result<bool> {
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..PROCESS_POWER_THROTTLING_STATE::default()
        };
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(ProcessPowerThrottling, &mut state) }?;
        let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
        Ok(state.ControlMask & state.StateMask & speed != 0)
    }

    /// Windows protects it, even from administrators.
    pub(crate) fn is_protected(&self) -> Result<bool> {
        let mut info = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(ProcessProtectionLevelInfo, &mut info) }?;
        Ok(info.ProtectionLevel != PROTECTION_LEVEL_NONE)
    }

    /// # Safety
    ///
    /// `T` is the structure for this question, and good with every content.
    unsafe fn ask<T>(&self, question: PROCESS_INFORMATION_CLASS, answer: &mut T) -> Result<()> {
        let size = size_of::<T>() as u32;
        // SAFETY: the handle is open, and the caller promises the rest.
        unsafe { GetProcessInformation(self.raw(), question, (&raw mut *answer).cast(), size) }
    }
}

fn arch_of(machine: IMAGE_FILE_MACHINE) -> Option<Arch> {
    match machine {
        machine if machine == IMAGE_FILE_MACHINE_I386 => Some(Arch::X86),
        machine if machine == IMAGE_FILE_MACHINE_AMD64 => Some(Arch::X64),
        machine if machine == IMAGE_FILE_MACHINE_ARMNT => Some(Arch::Arm32),
        machine if machine == IMAGE_FILE_MACHINE_ARM64 => Some(Arch::Arm64),
        _ => None,
    }
}

/// The name of a user, without the PC or the domain. `None`: the user does not exist any more. It
/// can take long, because Windows may ask another PC.
pub(crate) fn user_name(user: &[u8]) -> core::result::Result<Option<String>, Why> {
    let parts = usize::from(*user.get(1).ok_or(Why::SourceFailed)?);
    let length = parts
        .checked_mul(4)
        .and_then(|length| length.checked_add(8));
    if user.first() != Some(&1) || length != Some(user.len()) {
        return ERROR_INVALID_SID.or_why().map(|()| None);
    }
    // At an address that fits the numbers in it.
    let (words, _) = user.as_chunks::<4>();
    let words: Vec<u32> = words.iter().map(|word| u32::from_ne_bytes(*word)).collect();
    let [mut name, mut domain] = [[0; 257]; 2];
    let [mut name_length, mut domain_length] = [name.len() as u32; 2];
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the number of the user is complete, as checked above. Windows reads it, and writes no
    // more than each room holds, and three numbers.
    let found = unsafe {
        LookupAccountSidW(
            PCWSTR(null()),
            PSID(words.as_ptr().cast_mut().cast()),
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_length,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_length,
            &mut kind,
        )
    };
    match found {
        Ok(()) => Ok(Some(text(&name))),
        Err(error) if error.code() == ERROR_NONE_MAPPED.to_hresult() => Ok(None),
        Err(error) => Err(why(&error)),
    }
}

/// A setting that this version of Windows does not know.
pub(crate) fn or_unknown_here<T>(result: Result<T>) -> core::result::Result<T, Why> {
    result.map_err(|error| {
        if error.code() == ERROR_INVALID_PARAMETER.to_hresult() {
            Why::NotSupported
        } else {
            why(&error)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{own_account, own_process};
    use windows::Win32::System::Threading::PROCESS_QUERY_INFORMATION;

    #[test]
    fn this_process_tells_everything() {
        let own = own_process().unwrap();
        let own = Process::open_same(own, PROCESS_QUERY_INFORMATION).unwrap();
        let program = std::env::args().next().unwrap();
        assert!(own.command_line().unwrap().contains(&program));
        let expected = if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else {
            Arch::X64
        };
        assert_eq!(own.architecture().unwrap(), expected);
        assert_eq!(own.has(Shield::Dep), Ok(true));
        own.has(Shield::ControlFlowGuard).unwrap();
        own.gdi_objects().unwrap();
        own.user_objects().unwrap();
        own.dpi().unwrap();
        own.is_throttled().unwrap();
        assert_eq!(own.is_protected(), Ok(false));
    }

    #[test]
    fn users_have_names() {
        let own = user_name(&own_account().unwrap().user).unwrap().unwrap();
        assert!(own.eq_ignore_ascii_case(&std::env::var("USERNAME").unwrap()));
        // The system itself. Its name depends on the language of Windows.
        let system = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
        assert!(
            user_name(&system)
                .unwrap()
                .is_some_and(|name| !name.is_empty())
        );
        let nobody = [1, 1, 0, 0, 0, 0, 0, 5, 250, 250, 0, 0];
        assert_eq!(user_name(&nobody), Ok(None));
        for wrong in [&[][..], &[1], &[1, 2, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]] {
            assert!(user_name(wrong).is_err());
        }
    }
}
