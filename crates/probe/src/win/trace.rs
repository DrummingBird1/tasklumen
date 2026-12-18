//! A session of event tracing of our own, read while it runs.
//!
//! Only administrators, the members of "Performance Log Users" and services may start one, so the
//! app never does. The service does, for the network counters of each process.

use super::{why, wide};
use std::{ffi::c_void, mem, sync::Arc, thread::JoinHandle};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, WIN32_ERROR},
        System::Diagnostics::Etw::{
            CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, ENABLE_TRACE_PARAMETERS,
            ENABLE_TRACE_PARAMETERS_VERSION_2, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
            EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID, EVENT_PROPERTY_INFO, EVENT_RECORD,
            EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_QUERY, EVENT_TRACE_CONTROL_STOP,
            EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
            EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD,
            PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace, PropertyParamCount,
            PropertyParamFixedCount, PropertyParamLength, PropertyStruct, StartTraceW,
            TRACE_EVENT_INFO, TdhGetEventInformation, WNODE_FLAG_TRACED_GUID,
        },
    },
    core::{Error, GUID, PCWSTR, PWSTR},
};

/// What `OpenTraceW` gives back when it failed.
const NO_READER: u64 = u64::MAX;

/// Who gets the events. It is called on the thread of the session, one event after the other.
pub(crate) trait Sink: Send + Sync + 'static {
    fn event(&self, event: &Event<'_>);
}

/// One event, while the call lasts.
pub(crate) struct Event<'a> {
    record: &'a EVENT_RECORD,
}

impl Event<'_> {
    pub(crate) fn id(&self) -> u16 {
        self.record.EventHeader.EventDescriptor.Id
    }

    pub(crate) fn data(&self) -> &[u8] {
        let data = self.record.UserData.cast::<u8>();
        if data.is_null() {
            return &[];
        }
        // SAFETY: Windows says how long the data is, and it lives as long as the record.
        unsafe { std::slice::from_raw_parts(data, usize::from(self.record.UserDataLength)) }
    }

    /// The fields at the top level, as the provider describes them. It costs much, so it is asked
    /// once for each kind of event.
    pub(crate) fn fields(&self) -> Result<Vec<Field>, Why> {
        let mut size = 0_u32;
        // SAFETY: the record is valid during the call, and without a buffer only the size is written.
        let status = unsafe { TdhGetEventInformation(self.record, None, None, &mut size) };
        if status != ERROR_INSUFFICIENT_BUFFER.0 {
            return Err(failed(status));
        }
        // In units of eight bytes, so that the structure is aligned.
        let mut buffer = vec![0_u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer has at least `size` bytes and lives during the call.
        let status = unsafe {
            TdhGetEventInformation(
                self.record,
                None,
                Some(buffer.as_mut_ptr().cast::<TRACE_EVENT_INFO>()),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS.0 {
            return Err(failed(status));
        }
        let bytes: Vec<u8> = buffer.iter().flat_map(|unit| unit.to_ne_bytes()).collect();
        fields_of(&bytes).ok_or(Why::SourceFailed)
    }
}

/// A field of an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    pub(crate) name: String,
    /// In bytes. `None`: it depends on the event, or it is not known here.
    pub(crate) size: Option<usize>,
}

/// Reads a `TRACE_EVENT_INFO` that lies at the start of `bytes`.
fn fields_of(bytes: &[u8]) -> Option<Vec<Field>> {
    let info = read::<TRACE_EVENT_INFO>(bytes, 0)?;
    let first = mem::offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
    let step = mem::size_of::<EVENT_PROPERTY_INFO>();
    (0..info.TopLevelPropertyCount as usize)
        .map(|index| {
            let at = first.checked_add(index.checked_mul(step)?)?;
            let property = read::<EVENT_PROPERTY_INFO>(bytes, at)?;
            Some(Field {
                name: name_at(bytes, property.NameOffset as usize)?,
                size: size_of_property(&property),
            })
        })
        .collect()
}

/// A copy of what lies there, if it lies inside.
fn read<T: Copy>(bytes: &[u8], at: usize) -> Option<T> {
    let end = at.checked_add(mem::size_of::<T>())?;
    let part = bytes.get(at..end)?;
    // SAFETY: the part is long enough, and the read copies without needing an aligned address. The
    // types read here are plain numbers, for which every bit pattern is valid.
    Some(unsafe { part.as_ptr().cast::<T>().read_unaligned() })
}

/// A text of UTF-16 that ends with a zero.
fn name_at(bytes: &[u8], at: usize) -> Option<String> {
    let units: Vec<u16> = bytes
        .get(at..)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16(&units).ok()
}

fn size_of_property(property: &EVENT_PROPERTY_INFO) -> Option<usize> {
    let varies = PropertyStruct.0 | PropertyParamLength.0 | PropertyParamCount.0;
    if property.Flags.0 & varies != 0 || property.Flags.0 & PropertyParamFixedCount.0 != 0 {
        return None;
    }
    // SAFETY: without the flag for a structure, the field describes a simple type.
    let kind = unsafe { property.Anonymous1.nonStructType.InType };
    // SAFETY: without the flags for a counted field, this is the count.
    let count = unsafe { property.Anonymous2.count };
    // SAFETY: without the flag for a length in another field, this is the length.
    let length = unsafe { property.Anonymous3.length };
    if count > 1 {
        return None;
    }
    match kind {
        // Signed and unsigned bytes.
        2 | 3 => Some(1),
        // 16 bits.
        5 | 6 => Some(2),
        // 32 bits, also as a hexadecimal number, a decimal number with a point, and a yes or no.
        7 | 8 | 11 | 13 | 20 => Some(4),
        // 64 bits, also as a hexadecimal number, a decimal number with a point, and a time.
        9 | 10 | 12 | 17 | 21 => Some(8),
        // A GUID and a calendar time.
        15 | 18 => Some(16),
        // Bytes whose number the provider fixes.
        14 if length > 0 => Some(usize::from(length)),
        _ => None,
    }
}

fn failed(status: u32) -> Why {
    why(&WIN32_ERROR(status).into())
}

/// What a session asks of one provider.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Provider {
    pub(crate) guid: GUID,
    pub(crate) level: u8,
    pub(crate) keywords: u64,
    /// Only these events are delivered.
    pub(crate) events: &'static [u16],
}

/// A running session. At the end it is stopped, and its thread has ended before the sink goes.
pub(crate) struct Session {
    name: Vec<u16>,
    control: CONTROLTRACE_HANDLE,
    reader: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    /// Windows has the address of the inner value.
    sink: Box<Arc<dyn Sink>>,
}

impl Session {
    /// A session left behind under this name, by a service that crashed, is stopped first.
    pub(crate) fn start(name: &str, provider: &Provider, sink: Arc<dyn Sink>) -> Result<Self, Why> {
        let name = wide(name);
        let mut properties = Properties::new(name.len());
        let _ = properties.control(
            CONTROLTRACE_HANDLE::default(),
            &name,
            EVENT_TRACE_CONTROL_STOP,
        );

        let mut properties = Properties::new(name.len());
        let settings = properties.get_mut();
        settings.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // The clock of the processor's performance counter: cheap, and fine enough.
        settings.Wnode.ClientContext = 1;
        settings.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        // Seconds. The counters are read once a second at most.
        settings.FlushTimer = 1;
        let mut control = CONTROLTRACE_HANDLE::default();
        // SAFETY: the name ends with a zero, and the properties have room for it behind them.
        let status = unsafe { StartTraceW(&mut control, PCWSTR(name.as_ptr()), properties.raw()) };
        status.ok().map_err(|error| why(&error))?;
        // From here on, `Drop` stops it.
        let mut session = Self {
            name,
            control,
            reader: PROCESSTRACE_HANDLE { Value: NO_READER },
            thread: None,
            sink: Box::new(sink),
        };
        session.enable(provider)?;
        session.read()?;
        Ok(session)
    }

    fn enable(&self, provider: &Provider) -> Result<(), Why> {
        // `EVENT_FILTER_EVENT_ID`: "deliver these", a byte left free, the number of events, then
        // the events.
        let mut filter: Vec<u16> = vec![1, u16::try_from(provider.events.len()).unwrap_or(0)];
        filter.extend_from_slice(provider.events);
        let mut descriptor = EVENT_FILTER_DESCRIPTOR {
            Ptr: filter.as_ptr() as u64,
            Size: u32::try_from(filter.len().saturating_mul(2)).unwrap_or(0),
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut descriptor,
            FilterDescCount: 1,
            ..ENABLE_TRACE_PARAMETERS::default()
        };
        // SAFETY: the filter and its description live during the call, which copies them.
        let status = unsafe {
            EnableTraceEx2(
                self.control,
                &provider.guid,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                provider.level,
                provider.keywords,
                0,
                0,
                Some(&parameters),
            )
        };
        status.ok().map_err(|error| why(&error))
    }

    fn read(&mut self) -> Result<(), Why> {
        // SAFETY: a structure of numbers and pointers, for which zero means "none".
        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { mem::zeroed() };
        let mut name = self.name.clone();
        logfile.LoggerName = PWSTR(name.as_mut_ptr());
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        let sink: *const Arc<dyn Sink> = &*self.sink;
        logfile.Context = sink.cast_mut().cast::<c_void>();
        // SAFETY: the structure and the name live during the call. The context lives in `self`,
        // which waits for the thread before it lets it go.
        let reader = unsafe { OpenTraceW(&mut logfile) };
        if reader.Value == NO_READER {
            return Err(why(&Error::from_thread()));
        }
        self.reader = reader;
        let thread = std::thread::Builder::new()
            .name("tasklumen-trace".into())
            .spawn(move || {
                // SAFETY: the handle is open until the session closes it, after this has returned
                // or to make it return.
                let _ = unsafe { ProcessTrace(&[reader], None, None) };
            })
            .map_err(|_| Why::SourceFailed)?;
        self.thread = Some(thread);
        Ok(())
    }

    /// The events that Windows could not deliver since the session began.
    pub(crate) fn lost(&self) -> Result<u32, Why> {
        let mut properties = Properties::new(self.name.len());
        properties.control(self.control, &[0], EVENT_TRACE_CONTROL_QUERY)?;
        let settings = properties.get();
        // A lost buffer held at least one event.
        Ok(settings
            .EventsLost
            .saturating_add(settings.RealTimeBuffersLost))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut properties = Properties::new(self.name.len());
        let stopped = properties.control(self.control, &[0], EVENT_TRACE_CONTROL_STOP);
        debug_assert!(stopped.is_ok(), "{stopped:?}");
        if self.reader.Value != NO_READER {
            // SAFETY: the handle came from `OpenTraceW` and is closed once. It ends `ProcessTrace`.
            let _ = unsafe { CloseTrace(self.reader) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Windows calls it for each event.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: the record is valid during the call. Its context is the sink of the session, which
    // lives until this thread has ended.
    let Some(record) = (unsafe { record.as_ref() }) else {
        return;
    };
    // SAFETY: as above.
    let Some(sink) = (unsafe { record.UserContext.cast::<Arc<dyn Sink>>().as_ref() }) else {
        return;
    };
    sink.event(&Event { record });
}

/// `EVENT_TRACE_PROPERTIES` with room for the name of the session behind it.
struct Properties(Vec<u64>);

impl Properties {
    fn new(name_units: usize) -> Self {
        let head = mem::size_of::<EVENT_TRACE_PROPERTIES>();
        let size = head.saturating_add(name_units.saturating_mul(2));
        let mut properties = Self(vec![0; size.div_ceil(8)]);
        let settings = properties.get_mut();
        settings.Wnode.BufferSize = u32::try_from(size).unwrap_or(u32::MAX);
        settings.LoggerNameOffset = u32::try_from(head).unwrap_or(u32::MAX);
        properties
    }

    fn get(&self) -> &EVENT_TRACE_PROPERTIES {
        // SAFETY: the buffer is aligned for eight bytes, long enough, and zero is valid for every
        // field.
        unsafe { &*self.0.as_ptr().cast::<EVENT_TRACE_PROPERTIES>() }
    }

    fn get_mut(&mut self) -> &mut EVENT_TRACE_PROPERTIES {
        // SAFETY: as above.
        unsafe { &mut *self.0.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() }
    }

    fn raw(&mut self) -> *mut EVENT_TRACE_PROPERTIES {
        self.0.as_mut_ptr().cast()
    }

    /// `name` alone is used if `control` is none.
    fn control(
        &mut self,
        control: CONTROLTRACE_HANDLE,
        name: &[u16],
        code: EVENT_TRACE_CONTROL,
    ) -> Result<(), Why> {
        let name = if control.Value == 0 {
            PCWSTR(name.as_ptr())
        } else {
            PCWSTR::null()
        };
        // SAFETY: the properties have room for the name that Windows writes behind them, and the
        // name ends with a zero.
        let status = unsafe { ControlTraceW(control, name, self.raw(), code) };
        status.ok().map_err(|error| why(&error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Diagnostics::Etw::{
        EVENT_PROPERTY_INFO_0, EVENT_PROPERTY_INFO_0_0, EVENT_PROPERTY_INFO_1,
        EVENT_PROPERTY_INFO_2, PROPERTY_FLAGS,
    };

    fn property(kind: u16, length: u16, flags: i32) -> EVENT_PROPERTY_INFO {
        EVENT_PROPERTY_INFO {
            Flags: PROPERTY_FLAGS(flags),
            Anonymous1: EVENT_PROPERTY_INFO_0 {
                nonStructType: EVENT_PROPERTY_INFO_0_0 {
                    InType: kind,
                    ..EVENT_PROPERTY_INFO_0_0::default()
                },
            },
            Anonymous2: EVENT_PROPERTY_INFO_1 { count: 1 },
            Anonymous3: EVENT_PROPERTY_INFO_2 { length },
            ..EVENT_PROPERTY_INFO::default()
        }
    }

    #[test]
    fn a_field_has_a_size_only_if_every_event_has_the_same() {
        assert_eq!(size_of_property(&property(8, 4, 0)), Some(4));
        assert_eq!(size_of_property(&property(6, 2, 0)), Some(2));
        assert_eq!(size_of_property(&property(14, 16, 0)), Some(16));
        assert_eq!(size_of_property(&property(14, 0, 0)), None);
        assert_eq!(size_of_property(&property(8, 4, PropertyStruct.0)), None);
        assert_eq!(
            size_of_property(&property(14, 1, PropertyParamLength.0)),
            None
        );
        // A text.
        assert_eq!(size_of_property(&property(1, 0, 0)), None);
    }

    #[test]
    fn a_name_ends_at_its_zero_or_is_not_there() {
        let bytes: Vec<u8> = "xPID\0rest"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(name_at(&bytes, 2).as_deref(), Some("PID"));
        assert_eq!(name_at(&bytes, 400), None);
        assert_eq!(read::<u32>(&bytes, bytes.len().saturating_sub(2)), None);
    }
}
