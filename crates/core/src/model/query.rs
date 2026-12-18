//! Questions that are answered once, when somebody asks.

use super::{NicId, PortRow, ProcId, ProcSlow, Proto, Ratio, ServiceStart, Sig};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// Which programs keep a file or folder open.
    FileLockers {
        path: String,
        /// The user agreed to ask another PC. It counts only for the window: a program that asks
        /// cannot agree for the user.
        network_ok: bool,
        /// For a folder: also look for files that are open somewhere below it.
        below: bool,
    },
    /// Who uses a port. Without a port: all of them.
    PortOwners {
        port: Option<u16>,
        proto: Option<Proto>,
    },
    ProcDetails(ProcId),
    /// By the name that Windows uses.
    ServiceConfig(Arc<str>),
    StartupItems,
    Icon {
        of: IconOf,
        /// The width in pixels. The icon is as high as it is wide.
        size: u16,
    },
    /// The wireless network of this adapter. Its name can tell where the PC is, so Windows may ask
    /// the user for consent. Send this only after a click that asked for it.
    WiFi(NicId),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconOf {
    Process(ProcId),
    /// The path of a program that may not run now.
    Program(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Nothing more comes. Until then, every answer holds all that is known so far.
    pub done: bool,
    pub result: Result<Found, Refused>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Lockers(Lockers),
    Ports(Vec<PortRow>),
    Process(Box<ProcDetails>),
    Service(Box<ServiceDetails>),
    Startup(Vec<StartupItem>),
    Icon(Icon),
    WiFi(WiFi),
}

/// Why a question has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The question would send the name of the user to this server. Ask first, then ask again with
    /// `network_ok`.
    LeavesThisPc {
        server: String,
    },
    /// It is no path of a file or folder, or it names a device.
    NotAPath,
    /// There is no such file or service, or the adapter has no connection.
    NotFound,
    /// The process has ended.
    Ended,
    AccessDenied,
    /// The number of the error in Windows.
    Failed(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    /// The width and the height in pixels. Windows can have no icon as large as the one asked for.
    pub size: u16,
    /// Row by row from the top left. Each pixel has four bytes: red, green, blue, and how much it
    /// covers what is below. The colours are not multiplied with it.
    pub pixels: Arc<[u8]>,
}

/// It is only for the screen, so it cannot be written into a recording.
#[derive(Clone, Debug, PartialEq)]
pub struct WiFi {
    pub name: Arc<str>,
    pub signal: Ratio,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lockers {
    pub found: Vec<Locker>,
    /// `false`: there can be more that could not be seen, for example of other users.
    pub complete: bool,
}

/// A program that keeps a file open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Locker {
    pub proc: ProcId,
    pub file: Arc<str>,
    /// The name of the service for people, if a service has it open.
    pub service: Option<Arc<str>>,
    /// It uses the folder or a file in it, but nothing proves that it is in the way.
    pub likely: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcDetails {
    pub id: ProcId,
    pub slow: ProcSlow,
    /// The names for people of the services in it.
    pub services: Vec<Arc<str>>,
    pub version: Sig<Arc<str>>,
    pub product: Sig<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceDetails {
    pub name: Arc<str>,
    pub display_name: Arc<str>,
    pub description: Sig<Arc<str>>,
    pub start: Sig<ServiceStart>,
    pub command_line: Sig<Arc<str>>,
    pub account: Sig<Arc<str>>,
    /// Names of the services that it needs, and of those that need it.
    pub needs: Sig<Vec<Arc<str>>>,
    pub needed_by: Sig<Vec<Arc<str>>>,
}

/// A program that starts by itself when the user signs in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartupItem {
    pub name: Arc<str>,
    pub publisher: Sig<Arc<str>>,
    pub command: Arc<str>,
    pub source: StartupSource,
    pub enabled: Sig<bool>,
    /// On the clock of [`ProcId::start`].
    pub disabled_at: Option<u64>,
    pub running: Option<ProcId>,
    /// Only an administrator can switch it.
    pub needs_admin: bool,
    /// Measured at the last sign-in that Tasklumen has seen.
    pub impact: Sig<Impact>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StartupSource {
    UserRun,
    MachineRun,
    /// The same for 32-bit programs.
    MachineRun32,
    UserFolder,
    CommonFolder,
    ScheduledTask,
    Package,
}

/// How much a program delays the start. The limits are those that Windows uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Impact {
    Low,
    Medium,
    High,
}

impl Impact {
    /// From the processor time in milliseconds and the bytes that the program read and wrote.
    pub fn of(cpu_ms: u64, io_bytes: u64) -> Self {
        const KB: u64 = 1024;
        if cpu_ms > 1000 || io_bytes > 3 * KB * KB {
            Self::High
        } else if cpu_ms >= 300 || io_bytes >= 300 * KB {
            Self::Medium
        } else {
            Self::Low
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worse_of_processor_and_disk_decides_the_impact() {
        assert_eq!(Impact::of(0, 0), Impact::Low);
        assert_eq!(Impact::of(299, 307_199), Impact::Low);
        assert_eq!(Impact::of(300, 0), Impact::Medium);
        assert_eq!(Impact::of(0, 307_200), Impact::Medium);
        assert_eq!(Impact::of(1000, 3 << 20), Impact::Medium);
        assert_eq!(Impact::of(1001, 0), Impact::High);
        assert_eq!(Impact::of(0, (3 << 20) + 1), Impact::High);
    }
}
