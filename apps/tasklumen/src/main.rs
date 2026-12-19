//! Tasklumen, the app with the window.
// Not for the unit tests: a program without a console shows no results in one.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(all(windows, feature = "fault-switches"))]
mod faults;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod history;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod main_window;
#[cfg(windows)]
mod marks;
#[cfg(windows)]
mod settings;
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
