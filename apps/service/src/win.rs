//! Everything that calls Windows. Here is how something is done, and never whether it may be done.

mod accounts;
mod connection;
mod control;
mod details;
mod handles;
mod log;
mod process;
mod rights;
mod risky;
mod sampler;
mod server;
mod services;
mod sessions;
mod shared;
mod startup;
mod system;
#[cfg(test)]
mod tests;
mod threads;

use crate::os::Failure;
use std::process::ExitCode;
use tasklumen_ipc::msg::Refusal;
use tasklumen_ipc::names::arg;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::harden;
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

/// The whole program.
pub(crate) fn run() -> ExitCode {
    // The service never shows a window, but calls to the window system stay possible: the libraries
    // for sessions, events and COM have not been tried without them.
    harden::abort_on_panic();
    let missing = harden::at_start().and_then(|()| harden::forbid_foreign_code());
    let missing = match missing {
        Ok(missing) => missing,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if std::env::args_os()
        .skip(1)
        .any(|word| word == arg::SELF_CHECK)
    {
        return ExitCode::SUCCESS;
    }
    match control::run(missing) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("This program is a service. Windows starts it when Tasklumen needs it.");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// What an error of Windows means for a target.
fn failure(error: WinError) -> Failure {
    if error.is(ERROR_ACCESS_DENIED) {
        Failure::Refused(Refusal::NotAllowedByAcl)
    } else {
        Failure::Win32(error.code)
    }
}
