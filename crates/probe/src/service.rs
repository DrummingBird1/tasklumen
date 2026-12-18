//! What the optional service reads and checks.
//!
//! The service has the highest rights on the PC, so it is made of this part of the crate only:
//! without the threads of the engine and the crates that they need. The window reads the same things
//! through the engine, so both sides agree on what may be touched.

mod net;

use crate::{
    late::suspend,
    nt::processes::ProcessList,
    security_list,
    win::{Apartment, Clock, Process, services::Services, startup::known_folder},
};
use net::Net;
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::windows::io::BorrowedHandle,
    sync::Arc,
};
use tasklumen_core::model::{Mono, ProcId, Refusal, SecurityList, Sig, Why};
use windows::Win32::{
    Foundation::ERROR_FILE_NOT_FOUND, System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
    UI::Shell::FOLDERID_CommonStartup,
};
use windows_registry::{LOCAL_MACHINE, Type};

/// A process in the list of Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: ProcId,
    /// The number of the one that started it. By now it may belong to somebody else.
    pub parent: u32,
    /// The file name, without a path.
    pub name: Arc<str>,
}

/// All processes, as the engine reads them.
pub fn processes() -> Result<Vec<Listed>, Refusal> {
    let list = ProcessList::default()
        .read(Mono(0))
        .map_err(|_| Refusal::CheckFailed)?;
    let listed = list.rows.iter().map(|row| Listed {
        id: row.id,
        parent: row.parent_pid,
        name: row.name.clone(),
    });
    Ok(listed.collect())
}

/// A service in the list of Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// The name under which Windows knows it, such as `wuauserv`.
    pub name: String,
    pub shown_as: String,
    /// The process that it runs in. `None`: it does not run.
    pub pid: Option<u32>,
}

/// All services, also those that do not run.
pub fn services() -> Result<Vec<Service>, Refusal> {
    let all = Services::open().and_then(|services| services.all());
    let all = all.map_err(|_| Refusal::CheckFailed)?;
    let service = |service: crate::win::services::Service| Service {
        name: service.name,
        shown_as: service.display_name,
        pid: (service.pid != 0).then_some(service.pid),
    };
    Ok(all.into_iter().map(service).collect())
}

/// The services and folders of the programs that protect this PC. If the Security Center gives no
/// answer, as on Windows Server, the services of Windows count alone.
pub fn security() -> SecurityList {
    let _com = Apartment::enter();
    security_list::read().unwrap_or_else(|_| security_list::services_only())
}

/// Whether a service may be stopped, started or restarted.
///
/// `own` is the name of the service of Tasklumen. The event log keeps the record of what was done,
/// so it counts as a part of Windows. A service runs with a launch protection when its process is
/// protected.
pub fn check_service(
    name: &str,
    pid: Option<u32>,
    own: &str,
    security: &SecurityList,
) -> Result<(), Refusal> {
    if name.eq_ignore_ascii_case(own) {
        return Err(Refusal::SelfTarget);
    }
    if name.eq_ignore_ascii_case("EventLog") {
        return Err(Refusal::CoreWindows);
    }
    if security.covers_service(name) {
        return Err(Refusal::SecuritySoftware);
    }
    let Some(pid) = pid else {
        return Ok(());
    };
    let process = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION);
    let process = process.map_err(|_| Refusal::CheckFailed)?;
    let protected = process.is_protected().map_err(|_| Refusal::CheckFailed)?;
    let program = process.program().map_err(|_| Refusal::CheckFailed)?;
    if protected || security.covers_program(&program) {
        return Err(Refusal::SecuritySoftware);
    }
    Ok(())
}

/// Where Windows finds programs that start for every user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    /// The key `Run` of the 64-bit registry.
    Run64,
    /// The key `Run` of the 32-bit registry.
    Run32,
    /// The startup folder for all users.
    CommonFolder,
}

/// The names in one place: of the values in the registry, or of the files with their extension.
/// These are also the names under which Windows remembers whether an entry is switched off.
pub fn startup_names(place: Startup) -> Result<Vec<String>, Refusal> {
    let key = match place {
        Startup::Run64 => r"Software\Microsoft\Windows\CurrentVersion\Run",
        Startup::Run32 => r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
        Startup::CommonFolder => return folder_names(),
    };
    let key = match LOCAL_MACHINE.open(key) {
        Ok(key) => key,
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(Vec::new()),
        Err(_) => return Err(Refusal::CheckFailed),
    };
    let values = key.values().map_err(|_| Refusal::CheckFailed)?;
    // An empty value starts nothing, and only texts are commands.
    let starts = |(name, value): (String, windows_registry::Value)| {
        let is_text = matches!(value.ty(), Type::String | Type::ExpandString);
        let command = String::try_from(value).ok()?;
        (is_text && !command.trim().is_empty()).then_some(name)
    };
    Ok(values.filter_map(starts).collect())
}

fn folder_names() -> Result<Vec<String>, Refusal> {
    let folder = known_folder(&FOLDERID_CommonStartup).map_err(|_| Refusal::CheckFailed)?;
    let files = match fs::read_dir(&folder) {
        Ok(files) => files,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(Refusal::CheckFailed),
    };
    let name = |file: fs::DirEntry| {
        let name = file.file_name().into_string().ok()?;
        let is_file = file.file_type().ok()?.is_file();
        (is_file && !name.eq_ignore_ascii_case("desktop.ini")).then_some(name)
    };
    Ok(files.filter_map(|file| name(file.ok()?)).collect())
}

/// Whether this version of Windows can stop and continue all threads of a process.
pub fn can_suspend() -> bool {
    suspend::exists()
}

/// Stops all threads of a process that [`crate::guard::pin`] has opened for it.
pub fn suspend(process: BorrowedHandle<'_>) -> Result<(), Refusal> {
    suspend::suspend(process).map_err(|_| Refusal::CheckFailed)
}

pub fn resume(process: BorrowedHandle<'_>) -> Result<(), Refusal> {
    suspend::resume(process).map_err(|_| Refusal::CheckFailed)
}

/// Bytes of one process. `None`: not counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bytes {
    pub id: ProcId,
    /// Read and written, since the process began.
    pub disk: Option<[u64; 2]>,
    /// Received and sent, since the network was counted.
    pub net: Option<[u64; 2]>,
}

/// The counters of all processes at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// Empty if the processes could not be read.
    pub processes: Vec<Bytes>,
    /// Sends and receives since the last reading.
    pub events: u64,
    /// Those that Windows could not deliver, or that could not be understood.
    pub lost_events: u32,
}

/// Reads the bytes that each process moves.
///
/// Disk: the counters that Windows keeps in the list of processes. Network: a session of event
/// tracing named `Tasklumen-Net`, which only an administrator or a service may start. It runs
/// only between [`Counters::count_net`] with `true` and with `false`.
#[derive(Default)]
pub struct Counters {
    list: ProcessList,
    net: Option<Net>,
    /// Received and sent since the network was counted, for the processes that still run.
    totals: HashMap<ProcId, [u64; 2]>,
}

impl Counters {
    /// Whether Windows keeps disk counters for each process on this PC.
    pub fn has_disk(&mut self) -> bool {
        let own = std::process::id();
        let list = self.list.read(Clock::Windows.now());
        list.is_ok_and(|list| {
            let row = list.rows.iter().find(|row| row.id.pid == own);
            row.is_some_and(|row| matches!(row.disk, Sig::Value(_)))
        })
    }

    /// Whether the network can be counted: it starts the session once and stops it.
    pub fn has_net() -> bool {
        Net::start().is_ok()
    }

    /// Starts or ends the network counters. A new start counts from zero.
    pub fn count_net(&mut self, on: bool) -> Result<(), Refusal> {
        match (on, self.net.is_some()) {
            (true, false) => {
                self.net = Some(Net::start().map_err(refused)?);
                self.totals.clear();
            }
            (false, true) => {
                self.net = None;
                self.totals.clear();
            }
            _ => {}
        }
        Ok(())
    }

    /// `disk`: whether to fill in the disk counters.
    pub fn read(&mut self, disk: bool) -> Counted {
        let taken = self.net.as_mut().map(Net::take).unwrap_or_default();
        let Ok(list) = self.list.read(Clock::Windows.now()) else {
            return Counted {
                events: taken.events,
                lost_events: taken.lost,
                ..Counted::default()
            };
        };
        let by_pid: HashMap<u32, ProcId> =
            list.rows.iter().map(|row| (row.id.pid, row.id)).collect();
        // The bytes go to the process that has the number now. One that ended in between loses
        // its last bytes; one that was new in between gets them.
        for (pid, moved) in &taken.bytes {
            if let Some(id) = by_pid.get(pid) {
                let total = self.totals.entry(*id).or_default();
                for (sum, more) in total.iter_mut().zip(moved) {
                    *sum = sum.saturating_add(*more);
                }
            }
        }
        let running: HashSet<ProcId> = by_pid.values().copied().collect();
        self.totals.retain(|id, _| running.contains(id));
        let is_counting_net = self.net.is_some();
        let processes = list.rows.iter().map(|row| Bytes {
            id: row.id,
            disk: match row.disk {
                Sig::Value(transfer) if disk => Some([transfer.read, transfer.write]),
                _ => None,
            },
            net: is_counting_net.then(|| self.totals.get(&row.id).copied().unwrap_or_default()),
        });
        Counted {
            processes: processes.collect(),
            events: taken.events,
            lost_events: taken.lost,
        }
    }
}

fn refused(why: Why) -> Refusal {
    match why {
        Why::AccessDenied => Refusal::NotAllowedByAcl,
        _ => Refusal::CheckFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_has_processes_services_and_startup_places() {
        let processes = processes().unwrap();
        let own = std::process::id();
        let me = processes.iter().find(|process| process.id.pid == own);
        assert!(me.is_some_and(|me| me.name.to_lowercase().ends_with(".exe")));
        let services = services().unwrap();
        let log = services.iter().find(|service| service.name == "EventLog");
        assert!(log.is_some_and(|log| log.pid.is_some()));
        for place in [Startup::Run64, Startup::Run32, Startup::CommonFolder] {
            for name in startup_names(place).unwrap() {
                assert!(!name.is_empty());
            }
        }
    }

    #[test]
    fn windows_and_its_protection_keep_their_services() {
        let security = security();
        let check = |name, pid| check_service(name, pid, "TasklumenService", &security);
        assert_eq!(check("tasklumenservice", None), Err(Refusal::SelfTarget));
        assert_eq!(check("EventLog", None), Err(Refusal::CoreWindows));
        assert_eq!(check("WinDefend", None), Err(Refusal::SecuritySoftware));
        assert_eq!(check("Spooler", None), Ok(()));
    }

    #[test]
    fn the_disk_is_counted_only_when_asked() {
        let mut counters = Counters::default();
        let has_disk = counters.has_disk();
        let own = std::process::id();
        let counted = counters.read(true);
        let me = counted
            .processes
            .iter()
            .find(|bytes| bytes.id.pid == own)
            .unwrap();
        assert_eq!(me.disk.is_some(), has_disk);
        assert_eq!(me.net, None);
        let counted = counters.read(false);
        assert!(counted.processes.iter().all(|bytes| bytes.disk.is_none()));
        assert_eq!(counted.events, 0);
    }
}
