//! Installed as `tl.exe` beside the launcher, so that other programs can name a path without a
//! version. See the library of this package.

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    tasklumen_launcher::run_shim()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Tasklumen runs on Windows 10 and 11.");
    std::process::exit(1);
}
