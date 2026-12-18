//! What the device manager knows about a device. It answers from its own records, and no driver is
//! asked.

use super::{text, wide};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_DevNode_PropertyW,
                CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW,
                CM_Get_Device_Interface_PropertyW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL,
                CM_Locate_DevNodeW, CONFIGRET, CR_BUFFER_SMALL, CR_SUCCESS,
            },
            Properties::{
                DEVPKEY_Device_InstanceId, DEVPROP_TYPE_FILETIME, DEVPROP_TYPE_STRING, DEVPROPTYPE,
            },
        },
        Foundation::DEVPROPKEY,
    },
    core::{GUID, PCWSTR},
};

/// The paths of all devices that are there now and offer this interface.
pub(crate) fn interfaces(class: &GUID) -> Result<Vec<String>, Why> {
    for _ in 0..3 {
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        let mut length = 0;
        // SAFETY: Windows reads the class and writes one number.
        let sized = unsafe {
            CM_Get_Device_Interface_List_SizeW(&mut length, class, PCWSTR::null(), flags)
        };
        check(sized)?;
        let mut room = vec![0; length as usize];
        // SAFETY: Windows writes no more than the room holds.
        let read =
            unsafe { CM_Get_Device_Interface_ListW(class, PCWSTR::null(), &mut room, flags) };
        // A device can arrive in between.
        if read == CR_BUFFER_SMALL {
            continue;
        }
        check(read)?;
        let paths = room.split(|unit| *unit == 0);
        return Ok(paths.filter(|path| !path.is_empty()).map(text).collect());
    }
    Err(Why::SourceFailed)
}

/// A device in the tree of all devices.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DevNode(u32);

impl DevNode {
    /// The device behind one of the [`interfaces`].
    pub(crate) fn of_interface(path: &str) -> Result<Self, Why> {
        let path = wide(path);
        let id = property(|kind, room, length| {
            // SAFETY: the path ends with a zero. Windows writes no more than `length` bytes.
            unsafe {
                CM_Get_Device_Interface_PropertyW(
                    PCWSTR(path.as_ptr()),
                    &DEVPKEY_Device_InstanceId,
                    kind,
                    room,
                    length,
                    0,
                )
            }
        })
        .and_then(as_text)?;
        let id = wide(&id);
        let mut node = 0;
        // SAFETY: the name ends with a zero, and Windows writes one number.
        check(unsafe {
            CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
        })?;
        Ok(Self(node))
    }

    /// For a disk, this is what it is connected to.
    pub(crate) fn parent(self) -> Result<Self, Why> {
        let mut node = 0;
        // SAFETY: Windows writes one number.
        check(unsafe { CM_Get_Parent(&mut node, self.0, 0) })?;
        Ok(Self(node))
    }

    pub(crate) fn text(self, key: &DEVPROPKEY) -> Result<String, Why> {
        self.property(key).and_then(as_text)
    }

    /// 100 ns units since 1601, UTC.
    pub(crate) fn time(self, key: &DEVPROPKEY) -> Result<u64, Why> {
        let (kind, value) = self.property(key)?;
        match value.first_chunk() {
            Some(bytes) if kind == DEVPROP_TYPE_FILETIME => Ok(u64::from_le_bytes(*bytes)),
            _ => Err(Why::SourceFailed),
        }
    }

    fn property(self, key: &DEVPROPKEY) -> Result<(DEVPROPTYPE, Vec<u8>), Why> {
        property(|kind, room, length| {
            // SAFETY: Windows writes no more than `length` bytes into the room.
            unsafe { CM_Get_DevNode_PropertyW(self.0, key, kind, room, length, 0) }
        })
    }
}

fn property(
    ask: impl Fn(&mut DEVPROPTYPE, Option<*mut u8>, &mut u32) -> CONFIGRET,
) -> Result<(DEVPROPTYPE, Vec<u8>), Why> {
    /// No text about a device is longer.
    const ROOM: usize = 4096;
    let mut room = vec![0; ROOM];
    let mut length = ROOM as u32;
    let mut kind = DEVPROPTYPE::default();
    check(ask(&mut kind, Some(room.as_mut_ptr()), &mut length))?;
    room.truncate(length as usize);
    Ok((kind, room))
}

fn as_text((kind, value): (DEVPROPTYPE, Vec<u8>)) -> Result<String, Why> {
    if kind != DEVPROP_TYPE_STRING {
        return Err(Why::SourceFailed);
    }
    let units = value.as_chunks::<2>().0;
    let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    Ok(text(&units))
}

fn check(result: CONFIGRET) -> Result<(), Why> {
    if result == CR_SUCCESS {
        Ok(())
    } else {
        // These numbers are not those of the rest of Windows.
        log::debug!("the device manager says {}", result.0);
        Err(Why::SourceFailed)
    }
}
