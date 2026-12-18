//! What the optional service reads and checks.
//!
//! The service has the highest rights on the PC, so it is made of this part of the crate only:
//! without the threads of the engine and the crates that they need. The window reads the same things
//! through the engine, so both sides agree on what may be touched.

use crate::{
    late::suspend,
    nt::processes::ProcessList,
    security_list,
    win::{Apartment, Process, services::Services, startup::known_folder},
};
use std::{fs, os::windows::io::BorrowedHandle, sync::Arc};
use tasklumen_core::model::{Mono, ProcId, Refusal, SecurityList};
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
}
