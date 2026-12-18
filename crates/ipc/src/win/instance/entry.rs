//! The shared memory in which a running Tasklumen says who it is.

use crate::instance::InstanceInfo;
use crate::win::error::{Context, Result, WinError};
use crate::win::handle::{own, raw};
use crate::win::sd::LocalSd;
use crate::win::wide::Wide;
use std::os::windows::io::OwnedHandle;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_HANDLE,
    GetLastError, INVALID_HANDLE_VALUE,
};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::GetCurrentProcess;

/// It exists as long as somebody has it open.
#[derive(Debug)]
pub(super) struct Section(OwnedHandle);

impl Section {
    /// `None`: somebody has this name already.
    pub(super) fn create(name: &str, access: &str, info: &InstanceInfo) -> Result<Option<Self>> {
        let what = "become the one Tasklumen";
        let name = Wide::new(name)?;
        let security = LocalSd::new(access)?;
        // SAFETY: the name ends with a 0, and the security descriptor outlives the call.
        let section = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(std::ptr::from_ref(security.attributes())),
                PAGE_READWRITE,
                0,
                InstanceInfo::SIZE as u32,
                name.pcwstr(),
            )
        };
        // SAFETY: the call has no conditions.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let section = match section.context(what) {
            // SAFETY: the call succeeded, so this is a new handle that only we have.
            Ok(section) => Self(unsafe { own(section, what) }?),
            Err(error) if is_taken(error) => return Ok(None),
            Err(error) => return Err(error),
        };
        if existed {
            return Ok(None);
        }
        section.write(info)?;
        Ok(Some(section))
    }

    /// Only once, directly after it was created.
    fn write(&self, info: &InstanceInfo) -> Result<()> {
        let view = View::of(self, FILE_MAP_WRITE)?;
        let bytes = info.to_bytes();
        let Some((first, rest)) = bytes.split_first_chunk::<4>() else {
            return Ok(());
        };
        let place = view.0.Value.cast::<u8>();
        // SAFETY: the view is as long as the entry, we may write there, and nobody else does.
        unsafe {
            place
                .add(first.len())
                .copy_from_nonoverlapping(rest.as_ptr(), rest.len())
        };
        // SAFETY: a view begins at the start of a page, so its first number lies where a number
        // may lie. Others only read it.
        let complete = unsafe { AtomicU32::from_ptr(place.cast()) };
        // Whoever sees this sees the rest as well.
        complete.store(u32::from_ne_bytes(*first), Ordering::Release);
        Ok(())
    }
}

/// Another account in this Windows session has it, or it is another kind of object.
fn is_taken(error: WinError) -> bool {
    error.is(ERROR_ACCESS_DENIED) || error.is(ERROR_INVALID_HANDLE)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Entry {
    None,
    /// There is one, but not for us.
    Refused,
    /// Not written yet, or written by somebody who plays Tasklumen.
    Unfinished,
    Of(InstanceInfo),
}

pub(super) fn read(name: &str) -> Result<Entry> {
    let what = "look for a running Tasklumen";
    let name = Wide::new(name)?;
    // SAFETY: the name ends with a 0.
    let section = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, name.pcwstr()) };
    let section = match section.context(what) {
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        Ok(section) => Section(unsafe { own(section, what) }?),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => return Ok(Entry::None),
        Err(error) if is_taken(error) => return Ok(Entry::Refused),
        Err(error) => return Err(error),
    };
    // Any program of the user can have created it, with any size and without memory behind it.
    let Ok(view) = View::of(&section, FILE_MAP_READ) else {
        return Ok(Entry::Unfinished);
    };
    // Its first number is written last. So if the first copy has it, the second one has the rest.
    let complete = InstanceInfo::COMPLETE.to_le_bytes();
    let is_complete = view.copy().is_some_and(|copy| copy.starts_with(&complete));
    let info = is_complete.then(|| view.copy()).flatten();
    let info = info.and_then(|copy| InstanceInfo::from_bytes(&copy));
    Ok(info.map_or(Entry::Unfinished, Entry::Of))
}

/// The memory of a section, as far as an entry goes.
struct View(MEMORY_MAPPED_VIEW_ADDRESS);

impl View {
    fn of(section: &Section, access: FILE_MAP) -> Result<Self> {
        // SAFETY: the section is open during the call.
        let view = unsafe { MapViewOfFile(raw(&section.0), access, 0, 0, InstanceInfo::SIZE) };
        if view.Value.is_null() {
            return Err(WinError::last("open the entry of the running Tasklumen"));
        }
        Ok(Self(view))
    }

    /// `None`: there is no memory. A plain copy would end this program then.
    fn copy(&self) -> Option<[u8; InstanceInfo::SIZE]> {
        let mut bytes = [0; InstanceInfo::SIZE];
        let mut count = 0;
        // SAFETY: the call checks the address from which it reads, and `bytes` has room for this
        // many.
        unsafe {
            ReadProcessMemory(
                GetCurrentProcess(),
                self.0.Value,
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                Some(&raw mut count),
            )
        }
        .ok()?;
        (count == bytes.len()).then_some(bytes)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: the view is ours alone, and nobody uses its memory any more.
        let _ = unsafe { UnmapViewOfFile(self.0) };
    }
}
