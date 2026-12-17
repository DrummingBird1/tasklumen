//! For questions, and for the check before something is done to a process.

use super::Function;
use crate::{
    nt::{Block, bytes},
    win::{OrWhy, WlanClient, WlanMemory, why, wide},
};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{
            ERROR_INVALID_STATE, ERROR_NOT_FOUND, ERROR_RESOURCE_DATA_NOT_FOUND,
            ERROR_RESOURCE_LANG_NOT_FOUND, ERROR_RESOURCE_NAME_NOT_FOUND,
            ERROR_RESOURCE_TYPE_NOT_FOUND, ERROR_SERVICE_NOT_ACTIVE, HANDLE, WIN32_ERROR,
        },
        NetworkManagement::{
            IpHelper::ConvertInterfaceLuidToGuid,
            Ndis::NET_LUID_LH,
            WiFi::{
                WLAN_CONNECTION_ATTRIBUTES, WLAN_INTF_OPCODE, wlan_intf_opcode_current_connection,
            },
        },
        Storage::FileSystem::FILE_VER_GET_LOCALISED,
    },
    core::{BOOL, Error, GUID, HRESULT, Interface, PCWSTR},
};

/// What a program file says about its version. It stays away from the start of the program, because
/// its library is one that others like to replace.
#[derive(Debug)]
pub(crate) struct VersionInfo(Vec<u64>);

impl VersionInfo {
    /// `None`: the file says nothing. Its path has to be checked before.
    pub(crate) fn of(path: &str) -> Result<Option<Self>, Why> {
        type Size = unsafe extern "system" fn(u32, PCWSTR, *mut u32) -> u32;
        type Read = unsafe extern "system" fn(u32, PCWSTR, u32, u32, *mut c_void) -> BOOL;
        // SAFETY: these are the types of the functions.
        static SIZE: Function<Size> =
            unsafe { Function::new("version.dll", c"GetFileVersionInfoSizeExW") };
        // SAFETY: as above.
        static READ: Function<Read> =
            unsafe { Function::new("version.dll", c"GetFileVersionInfoExW") };
        const NOTHING: [HRESULT; 4] = [
            ERROR_RESOURCE_DATA_NOT_FOUND.to_hresult(),
            ERROR_RESOURCE_LANG_NOT_FOUND.to_hresult(),
            ERROR_RESOURCE_NAME_NOT_FOUND.to_hresult(),
            ERROR_RESOURCE_TYPE_NOT_FOUND.to_hresult(),
        ];
        /// It holds a few short texts. The file could say anything.
        const LIMIT: u32 = 1 << 20;

        let (size, read) = (SIZE.get()?, READ.get()?);
        let path = wide(path);
        let path = PCWSTR(path.as_ptr());
        // In the language of Windows, like everywhere else in it.
        let language = FILE_VER_GET_LOCALISED.0;
        let mut ignored = 0;
        // SAFETY: the path ends with a zero, and Windows writes one number.
        let length = unsafe { size(language, path, &mut ignored) };
        if length == 0 {
            let error = Error::from_thread();
            return if NOTHING.contains(&error.code()) {
                Ok(None)
            } else {
                Err(why(&error))
            };
        }
        if length > LIMIT {
            return Ok(None);
        }
        let mut room = vec![0_u64; (length as usize).div_ceil(8)];
        // SAFETY: the path ends with a zero. Windows writes no more than `length` bytes, which are
        // in the room.
        let done = unsafe { read(language, path, 0, length, room.as_mut_ptr().cast()) };
        done.ok().map_err(|error| why(&error))?;
        Ok(Some(Self(room)))
    }

    /// The languages in which it has texts, as the two numbers that Windows writes.
    pub(crate) fn languages(&self) -> Vec<(u16, u16)> {
        let Some((list, length)) = self.value(r"\VarFileInfo\Translation") else {
            return Vec::new();
        };
        let Some(list) = list.part(0, length as usize) else {
            return Vec::new();
        };
        let count = list.len().div_euclid(4);
        let pairs = list.entries(0, count, 4).into_iter().flatten();
        pairs
            .filter_map(|pair| Some((pair.u16(0)?, pair.u16(2)?)))
            .collect()
    }

    /// One text, such as `CompanyName`.
    pub(crate) fn words(&self, (language, page): (u16, u16), name: &str) -> Option<String> {
        let path = format!(r"\StringFileInfo\{language:04x}{page:04x}\{name}");
        let (words, length) = self.value(&path)?;
        // Here the length counts units of 2 bytes, and some programs write too large a number.
        let length = (length as usize).checked_mul(2)?.min(words.len());
        let words = words.text_at_start(length)?;
        Some(words.split('\0').next().unwrap_or_default().to_owned())
    }

    /// Everything from the value on, and its length.
    fn value(&self, path: &str) -> Option<(Block<'_>, u32)> {
        type Find =
            unsafe extern "system" fn(*const c_void, PCWSTR, *mut *mut c_void, *mut u32) -> BOOL;
        // SAFETY: this is the type of the function.
        static FIND: Function<Find> = unsafe { Function::new("version.dll", c"VerQueryValueW") };
        let find = FIND.get().ok()?;
        let path = wide(path);
        let (mut value, mut length) = (null_mut(), 0);
        // SAFETY: the block comes from `GetFileVersionInfoExW` and is complete. The path ends with a
        // zero. Windows writes one address and one number.
        let found = unsafe {
            find(
                self.0.as_ptr().cast(),
                PCWSTR(path.as_ptr()),
                &mut value,
                &mut length,
            )
        };
        let all = Block::new(bytes(&self.0));
        let place = found
            .as_bool()
            .then(|| all.offset_of(value.addr() as u64))??;
        Some((all.rest(place)?, length))
    }
}

/// An object of the desktop for a name such as `shell:AppsFolder\…`. The thread has to have COM.
pub(crate) fn shell_item<T: Interface>(name: &str) -> Result<T, Why> {
    type Create =
        unsafe extern "system" fn(PCWSTR, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    // SAFETY: this is the type of the function.
    static CREATE: Function<Create> =
        unsafe { Function::new("shell32.dll", c"SHCreateItemFromParsingName") };
    let create = CREATE.get()?;
    let name = wide(name);
    let mut item: *const c_void = null();
    // SAFETY: the name ends with a zero. Windows writes one address of an object of this kind.
    unsafe {
        create(
            PCWSTR(name.as_ptr()),
            null_mut(),
            &T::IID,
            (&raw mut item).cast::<*mut c_void>(),
        )
    }
    .ok()
    .map_err(|error| why(&error))?;
    if item.is_null() {
        return Err(Why::SourceFailed);
    }
    // SAFETY: Windows gave out this object, of the kind that was asked for, and it belongs only to
    // this value.
    Ok(unsafe { T::from_raw(item.cast_mut()) })
}

/// The name of the wireless network of this adapter, and how good the connection is from 0 to 100.
/// `None`: it has none, or the PC has nothing for it.
pub(crate) fn wifi(luid: u64) -> Result<Option<(String, u32)>, Why> {
    type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
    type Ask = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        WLAN_INTF_OPCODE,
        *const c_void,
        *mut u32,
        *mut *mut WLAN_CONNECTION_ATTRIBUTES,
        *mut c_void,
    ) -> u32;
    // SAFETY: these are the types of the functions.
    static OPEN: Function<Open> = unsafe { Function::new("wlanapi.dll", c"WlanOpenHandle") };
    // SAFETY: as above.
    static ASK: Function<Ask> = unsafe { Function::new("wlanapi.dll", c"WlanQueryInterface") };
    /// Windows Server comes without this part.
    const VERSION: u32 = 2;
    let (open, ask) = match (OPEN.get(), ASK.get()) {
        (Ok(open), Ok(ask)) => (open, ask),
        _ => return Ok(None),
    };
    let mut adapter = GUID::zeroed();
    let luid = NET_LUID_LH { Value: luid };
    // SAFETY: Windows reads the one number and writes the other one.
    unsafe { ConvertInterfaceLuidToGuid(&luid, &mut adapter) }.or_why()?;
    let (mut version, mut client) = (0, HANDLE::default());
    // SAFETY: the second value has to be null. Windows writes a number and a handle.
    let opened = unsafe { open(VERSION, null(), &mut version, &mut client) };
    if opened == ERROR_SERVICE_NOT_ACTIVE.0 {
        return Ok(None);
    }
    WIN32_ERROR(opened).or_why()?;
    // SAFETY: the handle is open and belongs to nobody yet.
    let client = unsafe { WlanClient::own(client) };
    let (mut length, mut answer) = (0, null_mut());
    // SAFETY: the handle is open, and this is the structure for this question. Windows writes a
    // number and an address.
    let asked = unsafe {
        ask(
            client.raw(),
            &adapter,
            wlan_intf_opcode_current_connection,
            null(),
            &mut length,
            &mut answer,
            null_mut(),
        )
    };
    if [ERROR_INVALID_STATE, ERROR_NOT_FOUND].contains(&WIN32_ERROR(asked)) {
        return Ok(None);
    }
    WIN32_ERROR(asked).or_why()?;
    // SAFETY: Windows gave out this memory, and nobody else gives it back.
    let answer = unsafe { WlanMemory::own(answer) }.ok_or(Why::SourceFailed)?;
    if (length as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
        return Err(Why::SourceFailed);
    }
    // SAFETY: the whole structure is there, as checked above.
    let answer = unsafe { answer.raw().read_unaligned() };
    let network = answer.wlanAssociationAttributes;
    let name = network.dot11Ssid.ucSSID;
    let name = name.get(..network.dot11Ssid.uSSIDLength as usize);
    let name = String::from_utf8_lossy(name.unwrap_or_default()).into_owned();
    Ok((!name.is_empty()).then_some((name, network.wlanSignalQuality)))
}
