//! Tasklumen, the app with the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(all(windows, feature = "fault-switches"))]
mod faults;
#[cfg(windows)]
mod main_window;
#[cfg(windows)]
mod marks;
#[cfg(windows)]
mod startup;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Tasklumen runs on Windows 10 and 11.");
    std::process::exit(1);
}
