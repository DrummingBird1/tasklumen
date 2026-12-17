//! The event log of Windows.
//!
//! A subscription rings a bell, and the thread then reads what is new. Only the number, the time
//! and one field of an event are asked for, never its text.

use super::Function;
use crate::{
    nt::{Block, bytes},
    shared::{Role, Shared},
    win::{EventLogHandle, OrWhy, why, wide},
};
use std::{ffi::c_void, ptr::null, sync::Arc};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{
            ERROR_EVT_CHANNEL_NOT_FOUND, ERROR_INVALID_OPERATION, ERROR_NO_MORE_ITEMS, HANDLE,
        },
        System::EventLog::{
            EVT_HANDLE, EVT_VARIANT_TYPE, EvtRenderContextValues, EvtRenderEventValues,
            EvtSubscribeStartAtOldestRecord, EvtVarTypeFileTime, EvtVarTypeGuid, EvtVarTypeString,
            EvtVarTypeUInt16,
        },
    },
    core::{BOOL, Error, HRESULT, PCWSTR},
};

/// What was asked for of an event, in this order.
const FIELDS: [&str; 5] = [
    "Event/System/Provider/@Name",
    "Event/System/EventID",
    "Event/System/TimeCreated/@SystemTime",
    "Event/EventData/Data[@Name='updateGuid']",
    "Event/EventData/Data[@Name='Scan ID']",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LogEntry {
    /// Who wrote it.
    pub(crate) provider: String,
    pub(crate) id: u16,
    /// In 100 ns units since 1601, UTC.
    pub(crate) time: u64,
    /// The number of the update or of the scan.
    pub(crate) link: Option<u128>,
}

/// A subscription to some events of one log.
#[derive(Debug)]
pub(crate) struct Log {
    subscription: EventLogHandle,
    fields: EventLogHandle,
    /// Its bell rings as long as the subscription lives.
    _shared: Arc<Shared>,
}

impl Log {
    /// `query` says which events. Those that are in the log already come first. From then on, the
    /// bell of this thread rings when there is a new one.
    pub(crate) fn open(
        channel: &str,
        query: &str,
        role: Role,
        shared: &Arc<Shared>,
    ) -> Result<Self, Why> {
        type Subscribe = unsafe extern "system" fn(
            EVT_HANDLE,
            HANDLE,
            PCWSTR,
            PCWSTR,
            EVT_HANDLE,
            *const c_void,
            *const c_void,
            u32,
        ) -> EVT_HANDLE;
        type MakeContext = unsafe extern "system" fn(u32, *const PCWSTR, u32) -> EVT_HANDLE;
        // SAFETY: these are the types of the functions. There is never a function to call back, so
        // its place takes any address.
        static SUBSCRIBE: Function<Subscribe> =
            unsafe { Function::new("wevtapi.dll", c"EvtSubscribe") };
        // SAFETY: as above.
        static MAKE_CONTEXT: Function<MakeContext> =
            unsafe { Function::new("wevtapi.dll", c"EvtCreateRenderContext") };

        let (subscribe, make_context) = (SUBSCRIBE.get()?, MAKE_CONTEXT.get()?);
        let names = FIELDS.map(wide);
        let names = names.each_ref().map(|name| PCWSTR(name.as_ptr()));
        // SAFETY: each name ends with a zero and lives as long as the call.
        let fields = unsafe {
            own(make_context(
                FIELDS.len() as u32,
                names.as_ptr(),
                EvtRenderContextValues.0,
            ))
        }?;
        let [channel, query] = [channel, query].map(wide);
        // SAFETY: both texts end with a zero. `_shared` keeps the bell open until the subscription
        // has ended, because the fields of a value end in the order in which they are written.
        let subscription = unsafe {
            own(subscribe(
                EVT_HANDLE::default(),
                shared.bell(role).raw(),
                PCWSTR(channel.as_ptr()),
                PCWSTR(query.as_ptr()),
                EVT_HANDLE::default(),
                null(),
                null(),
                EvtSubscribeStartAtOldestRecord.0,
            ))
        }?;
        Ok(Self {
            subscription,
            fields,
            _shared: shared.clone(),
        })
    }

    /// Everything that nobody has read yet. Windows rings only after the last one was read. After
    /// an error, the log has to be opened again.
    pub(crate) fn read(&self) -> Result<Vec<LogEntry>, Why> {
        /// Nobody ever has so many. A mistake must not go on for ever.
        const ROUNDS: usize = 256;
        let mut all = Vec::new();
        for _ in 0..ROUNDS {
            let some = self.next()?;
            if some.is_empty() {
                return Ok(all);
            }
            // One that cannot be read is left out.
            all.extend(some.iter().filter_map(|event| self.entry(event).ok()));
        }
        Err(Why::SourceFailed)
    }

    fn next(&self) -> Result<Vec<EventLogHandle>, Why> {
        type Next =
            unsafe extern "system" fn(EVT_HANDLE, u32, *mut EVT_HANDLE, u32, u32, *mut u32) -> BOOL;
        // SAFETY: this is the type of the function.
        static NEXT: Function<Next> = unsafe { Function::new("wevtapi.dll", c"EvtNext") };
        /// The second one means that the bell has not rung for this log since the last time. But it
        /// rings for other things too.
        const NOTHING_NEW: [HRESULT; 2] = [
            ERROR_NO_MORE_ITEMS.to_hresult(),
            ERROR_INVALID_OPERATION.to_hresult(),
        ];
        let next = NEXT.get()?;
        let mut found = [EVT_HANDLE::default(); 16];
        let mut count = 0;
        // SAFETY: the subscription is open. Windows writes no more handles than there is room for,
        // and one number.
        let asked = unsafe {
            next(
                self.subscription.raw(),
                found.len() as u32,
                found.as_mut_ptr(),
                0,
                0,
                &mut count,
            )
        };
        match asked.ok() {
            Err(error) if NOTHING_NEW.contains(&error.code()) => Ok(Vec::new()),
            Err(error) => Err(why(&error)),
            Ok(()) => Ok(found
                .into_iter()
                .take(count as usize)
                // SAFETY: Windows wrote this many new handles, which belong to nobody yet.
                .map(|event| unsafe { EventLogHandle::own(event) })
                .collect()),
        }
    }

    fn entry(&self, event: &EventLogHandle) -> Result<LogEntry, Why> {
        type Render = unsafe extern "system" fn(
            EVT_HANDLE,
            EVT_HANDLE,
            u32,
            u32,
            *mut c_void,
            *mut u32,
            *mut u32,
        ) -> BOOL;
        // SAFETY: this is the type of the function.
        static RENDER: Function<Render> = unsafe { Function::new("wevtapi.dll", c"EvtRender") };
        let render = RENDER.get()?;
        // The fields are short: two names, and numbers.
        let mut room = [0_u64; 256];
        let [mut used, mut count] = [0; 2];
        // SAFETY: both handles are open. Windows writes no more than the room holds, and two
        // numbers.
        unsafe {
            render(
                self.fields.raw(),
                event.raw(),
                EvtRenderEventValues.0,
                size_of_val(&room) as u32,
                room.as_mut_ptr().cast(),
                &mut used,
                &mut count,
            )
        }
        .or_why()?;
        let written = bytes(&room).get(..used as usize).unwrap_or_default();
        entry_of(Block::new(written)).ok_or(Why::SourceFailed)
    }
}

/// # Safety
///
/// If it is a handle, it belongs to nobody yet. Nothing came between this and the call that made
/// it.
unsafe fn own(handle: EVT_HANDLE) -> Result<EventLogHandle, Why> {
    if !handle.is_invalid() {
        // SAFETY: the caller promises it.
        return Ok(unsafe { EventLogHandle::own(handle) });
    }
    let error = Error::from_thread();
    let reason = why(&error);
    Err(
        if error.code() == ERROR_EVT_CHANNEL_NOT_FOUND.to_hresult() {
            Why::NotSupported
        } else {
            reason
        },
    )
}

/// The values of [`FIELDS`]. Each has 16 bytes: the value or its address, a number that says how
/// many there are, and the kind.
fn entry_of(values: Block<'_>) -> Option<LogEntry> {
    let value = |place: usize, kind: EVT_VARIANT_TYPE| {
        let one = values.entries(0, FIELDS.len(), 16)?.nth(place)?;
        (one.u32(12)? == kind.0.cast_unsigned()).then_some(one)
    };
    let words = |place| {
        let rest = values.rest(values.offset_of(value(place, EvtVarTypeString)?.u64(0)?)?)?;
        let mut end = 0_usize;
        while rest.u16(end)? != 0 {
            end = end.checked_add(2)?;
        }
        rest.text_at_start(end)
    };
    let guid = |place| {
        let address = value(place, EvtVarTypeGuid)?.u64(0)?;
        let bytes = values.at(address, 16)?;
        Some(
            u128::from(bytes.u32(0)?) << 96
                | u128::from(bytes.u16(4)?) << 80
                | u128::from(bytes.u16(6)?) << 64
                | u128::from(u64::from_be_bytes(bytes.bytes(8)?)),
        )
    };
    Some(LogEntry {
        provider: words(0)?,
        id: value(1, EvtVarTypeUInt16)?.u16(0)?,
        time: value(2, EvtVarTypeFileTime)?.u64(0)?,
        link: guid(3).or_else(|| guid_in(&words(4)?)),
    })
}

/// The number in `{01234567-89AB-CDEF-0123-456789ABCDEF}`.
fn guid_in(text: &str) -> Option<u128> {
    let digits = text.trim_matches(['{', '}']).replace('-', "");
    (digits.len() == 32 && digits.bytes().all(|letter| letter.is_ascii_hexdigit()))
        .then(|| u128::from_str_radix(&digits, 16).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUID: u128 = 0x0123_4567_89AB_CDEF_0123_4567_89AB_CDEF;

    #[test]
    fn a_number_is_the_same_as_text_and_as_bytes() {
        let text = "{01234567-89ab-CDEF-0123-456789ABCDEF}";
        assert_eq!(guid_in(text), Some(GUID));
        for wrong in [
            "",
            "{}",
            "{01234567-89ab-CDEF-0123-456789ABCDE}",
            "+1234567-89ab-CDEF-0123-456789ABCDEF",
        ] {
            assert_eq!(guid_in(wrong), None, "{wrong}");
        }
    }

    /// The block as Windows writes it, with the values first and then what they point to.
    fn block(link: Option<(i32, &[u8])>) -> Vec<u8> {
        let name: Vec<u8> = "Maker\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let after = 1000 + 16 * 5;
        let mut values = [(0_u64, 0); 5];
        values[0] = (after, EvtVarTypeString.0);
        values[1] = (43, EvtVarTypeUInt16.0);
        values[2] = (77, EvtVarTypeFileTime.0);
        let mut rest = name.clone();
        if let Some((kind, bytes)) = link {
            let place = if kind == EvtVarTypeGuid.0 { 3 } else { 4 };
            values[place] = (after + name.len() as u64, kind);
            rest.extend(bytes);
        }
        let mut all = Vec::new();
        for (value, kind) in values {
            all.extend(value.to_le_bytes());
            all.extend([0; 4]);
            all.extend(kind.to_le_bytes());
        }
        all.extend(rest);
        all
    }

    #[test]
    fn the_fields_come_from_their_places() {
        let entry = |link| LogEntry {
            provider: "Maker".into(),
            id: 43,
            time: 77,
            link,
        };
        let read = |bytes: &[u8]| entry_of(Block::written_at(1000, bytes));
        assert_eq!(read(&block(None)), Some(entry(None)));
        let mut bytes = [
            0x01234567_u32.to_le_bytes().as_slice(),
            &[0xAB, 0x89, 0xEF, 0xCD],
        ]
        .concat();
        bytes.extend(0x0123_4567_89AB_CDEF_u64.to_be_bytes());
        let with_bytes = block(Some((EvtVarTypeGuid.0, &bytes)));
        assert_eq!(read(&with_bytes), Some(entry(Some(GUID))));
        let words: Vec<u8> = "{01234567-89AB-CDEF-0123-456789ABCDEF}\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let with_text = block(Some((EvtVarTypeString.0, &words)));
        assert_eq!(read(&with_text), Some(entry(Some(GUID))));
        // Cut off, the number is missing, or everything.
        assert_eq!(read(&with_bytes[..with_bytes.len() - 1]), Some(entry(None)));
        assert_eq!(read(&with_text[..80]), None);
        assert_eq!(read(&with_text[..79]), None);
        assert_eq!(read(&[]), None);
    }
}
