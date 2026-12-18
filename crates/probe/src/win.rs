//! Calls into Windows, made safe.
//!
//! Everything that Windows wants back has a type here that gives it back at the end. A function
//! that can fail says so; none of them returns a wrong number instead.

mod clock;
mod com;
mod error;
mod handle;
mod machine;
mod owned;
mod process;
mod reports;
mod text;
mod thread;
mod window;

/// The windows of other programs.
pub(crate) mod desktop;
/// For drivers: disks, network adapters, graphics cards and performance counters.
pub(crate) mod device;
/// What the device manager knows.
pub(crate) mod devnode;
/// Paths, and what lies behind them.
pub(crate) mod files;
/// Graphics cards.
pub(crate) mod gpu;
/// Which files are open.
pub(crate) mod handles;
/// What the processor and the firmware say about themselves.
pub(crate) mod hardware;
/// Network interfaces, routes and TCP.
pub(crate) mod net;
/// Parts of Windows that answer through COM.
pub(crate) mod objects;
/// The icons of programs.
pub(crate) mod pictures;
/// Which ports are open.
pub(crate) mod ports;
/// Battery and speed.
pub(crate) mod power;
/// For questions, and for the check before something is done to a process.
pub(crate) mod query;
/// For the list of processes, the processor and the memory.
pub(crate) mod sampling;
/// The services of Windows.
pub(crate) mod services;
/// Who is signed in.
pub(crate) mod sessions;
/// What Windows starts when somebody signs in.
pub(crate) mod startup;
/// Sessions of event tracing, for the service.
#[cfg(feature = "service")]
pub(crate) mod trace;

#[cfg(test)]
pub(crate) use {clock::TestClock, thread::process_cycles};

pub(crate) use clock::{Clock, calendar, ticks};
pub(crate) use com::Apartment;
pub(crate) use error::{OrWhy, refused, take_error_number, why};
pub(crate) use files::Look;
pub(crate) use handle::{Alarm, Event, Handle};
pub(crate) use machine::{architecture, logical_processors, os_build, os_revision};
pub(crate) use owned::{
    ComMemory, EventLogHandle, GdiObject, GpuAdapter, MibTable, PdhQuery, RestartSession,
    ServiceHandle, WlanClient, WlanMemory, WtsList, WtsMemory, owned,
};
pub(crate) use process::{Process, own_account, own_process, session_of};
pub(crate) use reports::{NetworkReports, PowerModeReports, SecurityReports, ServiceReports};
pub(crate) use text::{system_folder, text, wide, windows_folder};
pub(crate) use thread::{Effort, Thread, silence_error_dialogs, thread_cycles};
pub(crate) use window::{HiddenWindow, Report};
