//! See the library of this package.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    tasklumen_launcher::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Tasklumen runs on Windows 10 and 11.");
    std::process::exit(1);
}
