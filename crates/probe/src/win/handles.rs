//! Which files are open, and by whom.

use super::{Handle, Look, OrWhy, Process, files::written};
use crate::nt::{Block, bytes};
use std::{fs::File, os::windows::io::AsRawHandle};
use tasklumen_core::model::Why;
use windows::{
    Wdk::{
        Storage::FileSystem::{FileProcessIdsUsingFileInformation, NtQueryInformationFile},
        System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS},
    },
    Win32::{
        Foundation::{
            DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_NOT_ENOUGH_MEMORY, HANDLE,
            STATUS_INFO_LENGTH_MISMATCH,
        },
        Storage::FileSystem::{
            FILE_NAME_NORMALIZED, FILE_NAME_OPENED, FILE_TYPE_DISK, GETFINALPATHNAMEBYHANDLE_FLAGS,
            GetFileType, GetFinalPathNameByHandleW, VOLUME_NAME_NT,
        },
        System::{
            Diagnostics::Debug::{
                SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
            },
            IO::IO_STATUS_BLOCK,
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JobObjectExtendedLimitInformation, SetInformationJobObject,
            },
            Threading::GetCurrentProcess,
        },
    },
    core::Result,
};

impl Look {
    /// The numbers of all processes that use this file or folder, and of this one.
    pub(crate) fn users(&self) -> core::result::Result<Vec<u32>, Why> {
        let mut room = vec![0_u64; 512];
        loop {
            let mut status = IO_STATUS_BLOCK::default();
            // SAFETY: the handle is open. Windows writes no more than the room holds, and the
            // status. It does not answer later, because the handle was opened without that.
            let asked = unsafe {
                NtQueryInformationFile(
                    self.raw(),
                    &mut status,
                    room.as_mut_ptr().cast(),
                    size_of_val(room.as_slice()) as u32,
                    FileProcessIdsUsingFileInformation,
                )
            };
            if asked == STATUS_INFO_LENGTH_MISMATCH && room.len() < 1 << 17 {
                room = vec![0; room.len().saturating_mul(4)];
                continue;
            }
            asked.or_why()?;
            let all = Block::new(bytes(&room));
            let read = || -> Option<Vec<u32>> {
                let count = all.u32(0)? as usize;
                let users = all.entries(8, count, 8)?;
                users.map(|user| user.u64(0)?.try_into().ok()).collect()
            };
            return read().ok_or(Why::SourceFailed);
        }
    }
}

/// Calls for a thread that may be lost. With some pipes, Windows does not answer before somebody
/// writes into them.
impl Process {
    /// What the process has open, if it is of this kind. It needs the full right to ask.
    pub(crate) fn handles(&self, kind: u32) -> core::result::Result<Vec<u64>, Why> {
        // SAFETY: the handle is open as long as this call lasts.
        let all = unsafe { handles_of(self.raw()) }?;
        Ok(all
            .into_iter()
            .filter(|(_, other)| *other == kind)
            .map(|(handle, _)| handle)
            .collect())
    }

    /// The path of an open file, beginning with the name of a device. `None`: it is no file on a
    /// disk. It needs the right to copy handles.
    pub(crate) fn file_behind(&self, handle: u64) -> Result<Option<String>> {
        let mut copy = HANDLE::default();
        // SAFETY: the process is open. Windows writes one handle, which belongs to nobody yet, and
        // the one of the other process stays as it is.
        let copy = unsafe {
            DuplicateHandle(
                self.raw(),
                HANDLE(handle as usize as *mut _),
                GetCurrentProcess(),
                &mut copy,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )?;
            Handle::own(copy)
        };
        // SAFETY: the copy is open.
        if unsafe { GetFileType(copy.raw()) } != FILE_TYPE_DISK {
            return Ok(None);
        }
        device_path(copy.raw()).map(Some)
    }
}

impl Look {
    /// Like those of [`Process::file_behind`].
    pub(crate) fn device_path(&self) -> Result<String> {
        device_path(self.raw())
    }
}

/// With long names. Windows asks the disk again for them, so it is done only for a path that can
/// have a short one, such as `PROGRA~1`.
fn device_path(file: HANDLE) -> Result<String> {
    let path = |kind: GETFINALPATHNAMEBYHANDLE_FLAGS| {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(kind.0 | VOLUME_NAME_NT.0);
        // SAFETY: whoever calls has the handle open. Windows writes no more than the buffer holds.
        written(|buffer| unsafe { GetFinalPathNameByHandleW(file, buffer, flags) })
    };
    let opened = path(FILE_NAME_OPENED)?;
    if opened.contains('~') {
        // Without the right to read a folder above it, there is only the short name.
        return Ok(path(FILE_NAME_NORMALIZED).unwrap_or(opened));
    }
    Ok(opened)
}

/// The number that Windows gives to handles of files. It differs between versions.
pub(crate) fn kind_of_files() -> core::result::Result<u32, Why> {
    let file = std::env::current_exe().and_then(File::open);
    let file = file.map_err(|_| Why::SourceFailed)?;
    let own = file.as_raw_handle() as usize as u64;
    // SAFETY: this handle always means the calling process.
    let all = unsafe { handles_of(GetCurrentProcess()) }?;
    let found = all.into_iter().find(|(handle, _)| *handle == own);
    found.map(|(_, kind)| kind).ok_or(Why::SourceFailed)
}

/// All handles of a process with the numbers of their kinds.
///
/// # Safety
///
/// `process` is an open handle of a process.
unsafe fn handles_of(process: HANDLE) -> core::result::Result<Vec<(u64, u32)>, Why> {
    /// Microsoft gives it this name: `ProcessHandleInformation`.
    const HANDLES: PROCESSINFOCLASS = PROCESSINFOCLASS(51);
    const ENTRY: usize = 40;
    /// For more than a million handles. A mistake must not take all the memory.
    const LIMIT: usize = 48 << 20;
    let mut room = vec![0_u64; 4096];
    loop {
        let size = size_of_val(room.as_slice());
        let mut length = 0;
        // SAFETY: the caller has the process open. Windows writes no more than the room holds, and
        // one number.
        let status = unsafe {
            let place = room.as_mut_ptr().cast();
            NtQueryInformationProcess(process, HANDLES, place, size as u32, &mut length)
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            // New handles can come between two tries.
            let wanted = (length as usize).max(size).saturating_mul(2);
            if wanted > LIMIT {
                return ERROR_NOT_ENOUGH_MEMORY.or_why().map(|()| Vec::new());
            }
            room = vec![0; wanted.div_ceil(8)];
            continue;
        }
        status.or_why()?;
        let all = Block::new(bytes(&room));
        let read = || -> Option<Vec<(u64, u32)>> {
            let count = usize::try_from(all.u64(0)?).ok()?;
            let entries = all.entries(16, count, ENTRY)?;
            entries
                .map(|entry| Some((entry.u64(0)?, entry.u32(28)?)))
                .collect()
        };
        return read().ok_or(Why::SourceFailed);
    }
}

/// Windows shows no messages about mistakes of this process.
pub(crate) fn be_silent() {
    // SAFETY: the call only changes a setting of this process.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
}

/// Holds processes that must not live longer than this value.
#[derive(Debug)]
pub(crate) struct Cage(Handle);

impl Cage {
    /// `memory`: how many bytes all of them may use.
    pub(crate) fn new(memory: usize) -> Result<Self> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = memory;
        // SAFETY: the new handle belongs to nobody yet. This is the structure for this setting, and
        // Windows only reads it.
        unsafe {
            let job = Handle::own(CreateJobObjectW(None, None)?);
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            Ok(Self(job))
        }
    }

    pub(crate) fn hold(&self, child: &std::process::Child) -> Result<()> {
        // SAFETY: both handles are open as long as this call lasts.
        unsafe { AssignProcessToJobObject(self.0.raw(), HANDLE(child.as_raw_handle())) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::own_process;
    use std::process::{Command, Stdio};
    use windows::Win32::System::Threading::{PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION};

    #[test]
    fn open_files_of_this_process_are_found() {
        let path = std::env::temp_dir().join(format!("tasklumen-{}.open", std::process::id()));
        let file = File::create(&path).unwrap();
        let rights = PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION;
        let own = Process::open_same(own_process().unwrap(), rights).unwrap();
        let look = Look::open(path.to_str().unwrap()).unwrap();
        let (users, expected) = (look.users().unwrap(), look.device_path().unwrap());
        let handles = own.handles(kind_of_files().unwrap()).unwrap();
        let handle = file.as_raw_handle() as usize as u64;
        let found = own.file_behind(handle).unwrap();
        drop((file, look));
        std::fs::remove_file(&path).unwrap();
        assert!(users.contains(&std::process::id()));
        assert!(handles.contains(&handle));
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_process_in_a_cage_ends_with_it() {
        let cage = Cage::new(64 << 20).unwrap();
        let program = format!(r"{}\more.com", crate::win::system_folder());
        let mut child = Command::new(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        cage.hold(&child).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        drop(cage);
        child.wait().unwrap();
    }
}
