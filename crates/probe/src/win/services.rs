//! The services of Windows.

use super::{OrWhy, ServiceHandle, ServiceReports, wide};
use crate::nt::bytes_mut;
use tasklumen_core::model::{ServiceStart, ServiceState, Why};
use windows::{
    Win32::{
        Foundation::ERROR_MORE_DATA,
        System::Services::{
            ENUM_SERVICE_STATUS_PROCESSW, ENUM_SERVICE_STATUSW, EnumDependentServicesW,
            EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW,
            QueryServiceConfig2W, QueryServiceConfigW, SC_ENUM_PROCESS_INFO,
            SC_EVENT_DATABASE_CHANGE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE,
            SERVICE_AUTO_START, SERVICE_BOOT_START, SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            SERVICE_CONFIG_DESCRIPTION, SERVICE_CONTINUE_PENDING, SERVICE_DELAYED_AUTO_START_INFO,
            SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW, SERVICE_DISABLED,
            SERVICE_ENUMERATE_DEPENDENTS, SERVICE_PAUSE_PENDING, SERVICE_PAUSED,
            SERVICE_QUERY_CONFIG, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_START_TYPE,
            SERVICE_STATE_ALL, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP_PENDING, SERVICE_STOPPED,
            SERVICE_SYSTEM_START, SERVICE_WIN32, SERVICE_WIN32_SHARE_PROCESS,
        },
    },
    core::{PCWSTR, PWSTR},
};

/// Windows starts a service of this kind for each user.
const PER_USER: u32 = 0x40 | 0x80;

/// The list of all services.
#[derive(Debug)]
pub(crate) struct Services(ServiceHandle);

#[derive(Clone, Debug)]
pub(crate) struct Service {
    /// The name that Windows uses, such as `wuauserv`.
    pub(crate) name: String,
    pub(crate) display_name: String,
    pub(crate) state: ServiceState,
    /// 0 if it does not run.
    pub(crate) pid: u32,
    pub(crate) shared: bool,
    pub(crate) per_user: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Config {
    pub(crate) start: Result<ServiceStart, Why>,
    pub(crate) display_name: String,
    /// The user as whom it runs.
    pub(crate) account: String,
    /// The names of the services that it needs.
    pub(crate) needs: Vec<String>,
    /// The command line with which Windows starts it.
    pub(crate) command: String,
    /// Empty if it has none.
    pub(crate) description: Result<String, Why>,
}

impl Services {
    pub(crate) fn open() -> Result<Self, Why> {
        let rights = SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE;
        // SAFETY: no pointer is passed, and the new handle belongs to nobody yet.
        let list = unsafe {
            ServiceHandle::own(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), rights).or_why()?)
        };
        Ok(Self(list))
    }

    pub(crate) fn all(&self) -> Result<Vec<Service>, Why> {
        /// Windows gives out no more than 256 KiB at once, and goes on from there the next time.
        const ROOM: usize = (256 << 10) / size_of::<u64>();
        const PARTS: usize = 64;
        let mut room = vec![0_u64; ROOM];
        let mut all = Vec::new();
        let mut place = 0;
        for _ in 0..PARTS {
            let [mut missing, mut count] = [0; 2];
            // SAFETY: Windows writes no more than the room holds, and three numbers.
            let asked = unsafe {
                EnumServicesStatusExW(
                    self.0.raw(),
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    Some(bytes_mut(&mut room)),
                    &mut missing,
                    &mut count,
                    Some(&mut place),
                    PCWSTR::null(),
                )
            };
            let more = asked
                .as_ref()
                .is_err_and(|error| error.code() == ERROR_MORE_DATA.to_hresult());
            if !more {
                asked.or_why()?;
            }
            let first = room.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>();
            // SAFETY: the room begins with `count` entries, and its address fits them.
            let part = unsafe { std::slice::from_raw_parts(first, count as usize) };
            // SAFETY: the texts of an entry are in the room too.
            all.extend(part.iter().filter_map(|one| unsafe { Service::of(one) }));
            if !more || part.is_empty() {
                return Ok(all);
            }
        }
        Err(Why::SourceFailed)
    }

    /// What is written about a service in the registry of Windows.
    pub(crate) fn config(&self, name: &str) -> Result<Config, Why> {
        let name = wide(name);
        // SAFETY: the name ends with a zero, and the new handle belongs to nobody yet.
        let service = unsafe {
            let name = PCWSTR(name.as_ptr());
            ServiceHandle::own(OpenServiceW(self.0.raw(), name, SERVICE_QUERY_CONFIG).or_why()?)
        };
        // No answer is longer than that.
        let mut room = [0_u64; 1024];
        let size = size_of_val(&room) as u32;
        let mut missing = 0;
        let config = room.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        // SAFETY: Windows writes no more than the room holds. After a success the structure is
        // there, and its text is in the room too.
        let (start, [command, display_name, account], needs) = unsafe {
            QueryServiceConfigW(service.raw(), Some(config), size, &mut missing).or_why()?;
            (
                (*config).dwStartType,
                [
                    (*config).lpBinaryPathName,
                    (*config).lpDisplayName,
                    (*config).lpServiceStartName,
                ]
                .map(|text| words(text)),
                list_of_words((*config).lpDependencies),
            )
        };
        let delayed = start == SERVICE_AUTO_START && {
            let info = SERVICE_CONFIG_DELAYED_AUTO_START_INFO;
            // SAFETY: as above, with another structure.
            unsafe {
                QueryServiceConfig2W(
                    service.raw(),
                    info,
                    Some(bytes_mut(&mut room)),
                    &mut missing,
                )
                .is_ok()
                    && (*room.as_ptr().cast::<SERVICE_DELAYED_AUTO_START_INFO>())
                        .fDelayedAutostart
                        .as_bool()
            }
        };
        // SAFETY: as above.
        let description = unsafe {
            QueryServiceConfig2W(
                service.raw(),
                SERVICE_CONFIG_DESCRIPTION,
                Some(bytes_mut(&mut room)),
                &mut missing,
            )
            .or_why()
            .map(|()| {
                let found = room.as_ptr().cast::<SERVICE_DESCRIPTIONW>();
                words((*found).lpDescription)
            })
        };
        Ok(Config {
            start: start_of(start, delayed),
            display_name,
            account,
            // A group of services has a sign in front of its name.
            needs: needs
                .into_iter()
                .filter(|name| !name.starts_with('+'))
                .collect(),
            command,
            description,
        })
    }

    /// The names of the services that need this one, running or not.
    pub(crate) fn needed_by(&self, name: &str) -> Result<Vec<String>, Why> {
        let name = wide(name);
        // SAFETY: the name ends with a zero, and the new handle belongs to nobody yet.
        let service = unsafe {
            let name = PCWSTR(name.as_ptr());
            let rights = SERVICE_ENUMERATE_DEPENDENTS;
            ServiceHandle::own(OpenServiceW(self.0.raw(), name, rights).or_why()?)
        };
        // Windows gives out no more than that.
        let mut room = vec![0_u64; 32 << 10];
        let size = size_of_val(room.as_slice()) as u32;
        let [mut missing, mut count] = [0; 2];
        let first = room.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
        // SAFETY: Windows writes no more than the room holds, and two numbers. After a success the
        // room begins with `count` entries, whose texts are in it too.
        unsafe {
            EnumDependentServicesW(
                service.raw(),
                SERVICE_STATE_ALL,
                Some(first),
                size,
                &mut missing,
                &mut count,
            )
            .or_why()?;
            let all = std::slice::from_raw_parts(first, count as usize);
            Ok(all.iter().map(|one| words(one.lpServiceName)).collect())
        }
    }

    /// Windows says when a service is added or removed. Nobody can ask it to report the state of
    /// all services: that needs a handle to each of them, and a service with an open handle cannot
    /// be removed.
    pub(crate) fn reports(
        report: impl Fn() + Send + Sync + 'static,
    ) -> Result<ServiceReports, Why> {
        ServiceReports::of(Self::open()?.0, SC_EVENT_DATABASE_CHANGE, report)
    }
}

impl Service {
    /// # Safety
    ///
    /// The texts of `entry` are still there.
    unsafe fn of(entry: &ENUM_SERVICE_STATUS_PROCESSW) -> Option<Self> {
        let status = &entry.ServiceStatusProcess;
        let kind = status.dwServiceType.0;
        // SAFETY: the caller promises it.
        let [name, display_name] =
            unsafe { [words(entry.lpServiceName), words(entry.lpDisplayName)] };
        Some(Self {
            name,
            display_name,
            state: state_of(status.dwCurrentState)?,
            pid: status.dwProcessId,
            shared: kind & SERVICE_WIN32_SHARE_PROCESS.0 != 0,
            per_user: kind & PER_USER != 0,
        })
    }
}

/// # Safety
///
/// `text` is null, or points to text with a zero at the end.
unsafe fn words(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises it.
    super::text(unsafe { text.as_wide() })
}

/// # Safety
///
/// `list` is null, or points to texts that each end with a zero, with an empty one at the end.
unsafe fn list_of_words(list: PWSTR) -> Vec<String> {
    let mut all = Vec::new();
    let mut next = list;
    while !next.is_null() {
        // SAFETY: the caller promises it.
        let units = unsafe { next.as_wide() };
        if units.is_empty() {
            break;
        }
        all.push(super::text(units));
        // SAFETY: there is at least the empty text behind this one.
        next = PWSTR(unsafe { next.0.add(units.len()).add(1) });
    }
    all
}

fn state_of(state: SERVICE_STATUS_CURRENT_STATE) -> Option<ServiceState> {
    Some(match state {
        SERVICE_STOPPED => ServiceState::Stopped,
        SERVICE_START_PENDING => ServiceState::StartPending,
        SERVICE_STOP_PENDING => ServiceState::StopPending,
        SERVICE_RUNNING => ServiceState::Running,
        SERVICE_CONTINUE_PENDING => ServiceState::ContinuePending,
        SERVICE_PAUSE_PENDING => ServiceState::PausePending,
        SERVICE_PAUSED => ServiceState::Paused,
        _ => return None,
    })
}

fn start_of(start: SERVICE_START_TYPE, delayed: bool) -> Result<ServiceStart, Why> {
    Ok(match start {
        SERVICE_AUTO_START if delayed => ServiceStart::AutomaticDelayed,
        SERVICE_AUTO_START | SERVICE_BOOT_START | SERVICE_SYSTEM_START => ServiceStart::Automatic,
        SERVICE_DEMAND_START => ServiceStart::Manual,
        SERVICE_DISABLED => ServiceStart::Disabled,
        _ => return Err(Why::SourceFailed),
    })
}
