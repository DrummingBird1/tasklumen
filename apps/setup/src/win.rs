//! Windows itself: files, the service, programs and windows. Everything unsafe in this crate is
//! here.

pub mod app;
pub mod desktop;
pub mod dialog;
pub mod disk;
pub mod environment;
pub mod holders;
pub mod page;
pub mod pc;
pub mod programs;
pub mod service;
pub mod shortcut;
#[cfg(test)]
pub mod testing;
pub mod window;
