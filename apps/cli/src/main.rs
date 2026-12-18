//! The command line of Tasklumen.

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    let mut words = std::env::args_os().skip(1).peekable();
    // Setup asks every program, to know that Windows lets it run.
    if words.peek().is_some_and(|word| word == "--selfcheck") && words.len() == 1 {
        return ExitCode::SUCCESS;
    }
    // Only Tasklumen itself starts it this way.
    if words.next().is_some_and(|word| word == "__scan")
        && let Some(folder) = words.next()
    {
        return tasklumen_probe::scan_child(&folder);
    }
    eprintln!("This version has no commands yet.");
    ExitCode::FAILURE
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("Tasklumen needs Windows.");
    ExitCode::FAILURE
}
