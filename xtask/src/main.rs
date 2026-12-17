//! Tools for developing Tasklumen. They are never shipped.
//!
//! - `cargo xtask load` puts a known load on the processor, the memory, the disk or the graphics
//!   card, to see whether Tasklumen finds it.
//! - `cargo xtask sweep` replays recordings with other values of one threshold, to see which
//!   verdicts change.
//! - `cargo xtask accuracy` puts our numbers beside the counters of Windows and says where they
//!   differ by too much.

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("There are no tools yet.");
    ExitCode::FAILURE
}
