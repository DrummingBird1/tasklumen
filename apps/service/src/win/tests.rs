//! What several tests of the Windows side need.

use crate::os::{Failure, Listed, Service, StartupEntry};
use crate::probe::{Probe, Reading, Rights};
use std::os::windows::process::CommandExt;
use std::process::{Child as StdChild, Command, Stdio};
use std::sync::{Arc, Mutex};
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::msg::{ExtraProc, Refusal, StartupSource, Streams};
use tasklumen_ipc::win::clock;
use tasklumen_ipc::win::process::Process;
use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, PROCESS_ACCESS_RIGHTS, PROCESS_SET_INFORMATION, PROCESS_SUSPEND_RESUME,
    PROCESS_TERMINATE,
};

/// A program of Windows that waits for a line which never comes. It ends with this value.
pub(super) struct Child {
    child: StdChild,
    id: ProcId,
}

impl Child {
    pub(super) const ARGUMENTS: &str = "/d /c set /p line=";

    pub(super) fn start() -> Self {
        Self::writing_to(Stdio::null())
    }

    /// Windows opens `output` for it.
    pub(super) fn writing_to(output: Stdio) -> Self {
        let system = std::env::var("SystemRoot").unwrap();
        let child = Command::new(format!(r"{system}\System32\cmd.exe"))
            .raw_arg(Self::ARGUMENTS)
            .stdin(Stdio::piped())
            .stdout(output)
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();
        let process = Process::open(child.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap();
        let id = process.id().unwrap();
        Self { child, id }
    }

    pub(super) fn id(&self) -> ProcId {
        self.id
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Opens every process without a question. Only for those that a test has started itself.
#[derive(Default)]
pub(super) struct NoGuard {
    /// What is being counted at the moment.
    pub(super) counted: Arc<Mutex<Streams>>,
}

impl Probe for NoGuard {
    fn processes(&self) -> Result<Vec<Listed>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn pin(&self, id: ProcId, rights: Rights, _: &[u32]) -> Result<Process, Refusal> {
        let rights = match rights {
            Rights::Terminate => PROCESS_TERMINATE,
            Rights::SuspendResume => PROCESS_SUSPEND_RESUME,
            Rights::SetInformation => PROCESS_SET_INFORMATION,
        };
        Process::open(id.pid, rights).map_err(|error| {
            if error.is(ERROR_INVALID_PARAMETER) {
                Refusal::Gone
            } else {
                Refusal::NotAllowedByAcl
            }
        })
    }

    fn check_again(&self, _: &Process, _: ProcId) -> Result<(), Refusal> {
        Ok(())
    }

    fn suspend(&self, _: &Process) -> Result<(), Failure> {
        Err(Failure::Unsupported)
    }

    fn resume(&self, _: &Process) -> Result<(), Failure> {
        Err(Failure::Unsupported)
    }

    fn can_suspend(&self) -> bool {
        false
    }

    fn services(&self) -> Result<Vec<Service>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn check_service(&self, _: &Service) -> Result<(), Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn startup_entries(&self, _: StartupSource) -> Result<Vec<StartupEntry>, Refusal> {
        Err(Refusal::CheckFailed)
    }

    fn available(&self) -> Streams {
        Streams::DISK
    }

    fn measure(&self, streams: Streams) {
        *self.counted.lock().unwrap() = streams;
    }

    /// All of them read all the time. They are so many that the pipe cannot hold a whole sample.
    fn read(&self) -> Reading {
        let at = clock::now();
        let busy = |pid| ExtraProc {
            id: ProcId {
                pid,
                start: u64::MAX,
            },
            net_rx: None,
            net_tx: None,
            disk_read: Some(at.0),
            disk_write: None,
        };
        Reading {
            at,
            processes: (0..5000).map(busy).collect(),
            events: 0,
            lost_events: 0,
        }
    }
}
