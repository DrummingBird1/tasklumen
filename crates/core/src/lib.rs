//! What Tasklumen knows about a PC, and what it concludes from it.
//!
//! This crate does no I/O, reads no clock and calls no Windows function: everything it needs is
//! passed in. So the same code can run in the app, in the command line, in tests with recorded data
//! and in a demo for the browser.

pub mod model;
