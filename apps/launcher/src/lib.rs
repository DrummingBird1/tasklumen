//! Opens Tasklumen, or Windows Task Manager whenever that does not work.
//!
//! Windows starts this program in place of its Task Manager if the user has turned that on, and it
//! may do so with administrator rights and without a question. Any program of the user can make
//! that happen. So the command line, the environment, the current folder and the settings of the
//! user are hostile, and only two programs can ever be started from here.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

#[forbid(unsafe_code)]
pub mod decide;
#[forbid(unsafe_code)]
pub mod entry;
#[cfg(windows)]
#[doc(hidden)]
pub mod win;

/// The whole program.
#[cfg(windows)]
pub fn run() -> std::process::ExitCode {
    // Without this protection the program can still open a task manager.
    let _ = tasklumen_ipc::win::harden::at_start();
    let entry = entry::Entry::of(std::env::args_os().skip(1));
    exit_code(win::run(win::World::of_this_pc(), entry))
}

/// The whole program `tl.exe` outside the folder of a version: it starts the `tl.exe` of the
/// current version.
#[cfg(windows)]
pub fn run_shim() -> std::process::ExitCode {
    use std::io::Write;

    let problem = match win::shim::run() {
        Ok(Some(code)) => std::process::exit(code.cast_signed()),
        Ok(None) => "Tasklumen is not installed, or its setup has not finished".to_owned(),
        Err(error) => error.to_string(),
    };
    // Nobody may be there to read it.
    let _ = writeln!(std::io::stderr(), "tl: {problem}");
    exit_code(tasklumen_ipc::names::exit::NO_VERSION)
}

/// All of ours are small numbers.
#[cfg(windows)]
fn exit_code(code: u32) -> std::process::ExitCode {
    u8::try_from(code).unwrap_or(u8::MAX).into()
}
