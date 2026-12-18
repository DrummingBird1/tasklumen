//! Tools for developing Tasklumen. They are never shipped.
//!
//! - `cargo xtask package` builds every program for one kind of PC and makes what people download:
//!   setup with the files of an installed copy inside, and the portable ZIP. Beside them lie the two
//!   payloads for `tasklumen-release draft`.
//!
//! Planned:
//!
//! - `cargo xtask load` puts a known load on the processor, the memory, the disk or the graphics
//!   card, to see whether Tasklumen finds it.
//! - `cargo xtask sweep` replays recordings with other values of one threshold, to see which
//!   verdicts change.
//! - `cargo xtask accuracy` puts our numbers beside the counters of Windows and says where they
//!   differ by too much.

mod package;

use clap::Command;
use std::process::ExitCode;

fn main() -> ExitCode {
    let command = Command::new("xtask")
        .about("Tools for developing Tasklumen")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(package::command());
    let result = match command.get_matches().subcommand() {
        Some(("package", matches)) => {
            package::Options::from(matches).and_then(|o| package::run(&o))
        }
        _ => Ok(()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
