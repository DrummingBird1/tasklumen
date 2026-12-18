//! The calls to Windows and to the service.

#[cfg(test)]
mod tests;

use crate::approve::{Order, Refused, Target, World, approve};
use std::process::ExitCode;
use std::time::Duration;
use tasklumen_ipc::frame::FrameError;
use tasklumen_ipc::ids::{GrantRequestId, ProcId};
use tasklumen_ipc::msg::{Reply, Request, Role};
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::client::{Client, ClientError};
use tasklumen_ipc::win::harden;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::server::version_of_client;
use tasklumen_ipc::win::token::with_privilege;
use windows::Win32::Foundation::ERROR_NOT_ALL_ASSIGNED;
use windows::Win32::Security::SE_DEBUG_NAME;
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

/// How long the service may take for an answer.
const ANSWER: Duration = Duration::from_secs(10);

/// The whole program.
pub(crate) fn run() -> ExitCode {
    match obey() {
        Ok(()) => ExitCode::SUCCESS,
        Err(refused) => {
            // Seen only by somebody who has started this program by hand.
            eprintln!("{refused}");
            ExitCode::FAILURE
        }
    }
}

fn obey() -> Result<(), Refused> {
    harden::abort_on_panic();
    harden::at_start()?;
    // What this Windows does not have is only a second line of defence, and nobody is here to be
    // told.
    let _missing = harden::forbid_foreign_code()?;
    match Order::read(std::env::args_os().skip(1))? {
        Order::SelfCheck => Ok(()),
        Order::Approve(request) => {
            let mut world = Connected {
                install: Install::of_this_pc()?,
                service: Client::connect(Role::Approver)?,
            };
            approve(&mut world, request)
        }
    }
}

struct Connected {
    install: Install,
    service: Client,
}

/// The service has said something that does not belong here.
const WRONG_ANSWER: Refused = Refused::Service(ClientError::Protocol(FrameError::Payload));

impl World for Connected {
    type Client = Process;

    fn target(&mut self, request: GrantRequestId) -> Result<Target, Refused> {
        let question = Request::InspectGrant { request };
        match self.service.request(&question, ANSWER)? {
            Reply::GrantTarget { client, session } => Ok(Target { client, session }),
            _ => Err(WRONG_ANSWER),
        }
    }

    fn session(&self) -> Result<u32, Refused> {
        Ok(Process::current()?.session()?)
    }

    fn open(&self, client: ProcId) -> Result<Process, Refused> {
        let open = || Process::open_exact(client, PROCESS_ACCESS_RIGHTS(0));
        // It can belong to another user than this administrator. Then Windows opens it only with
        // this privilege.
        let process = match with_privilege(SE_DEBUG_NAME, open) {
            // A policy can take it away. For his own programs he does not need it.
            Err(error) if error.is(ERROR_NOT_ALL_ASSIGNED) => open(),
            result => result,
        };
        process?.ok_or(Refused::Gone)
    }

    fn is_tasklumen(&self, client: &Process) -> bool {
        version_of_client(&self.install, client, &[file::APP, file::CLI]).is_some()
    }

    fn approve(&mut self, request: GrantRequestId) -> Result<(), Refused> {
        match self
            .service
            .request(&Request::Approve { request }, ANSWER)?
        {
            Reply::Ok => Ok(()),
            _ => Err(WRONG_ANSWER),
        }
    }

    fn stay(&mut self) {
        // The service has nothing to say to this program, except by ending the connection.
        while self.service.next_event(None, None).is_ok() {}
    }
}
