//! What Tasklumen knows about a PC, and what it concludes from it.
//!
//! This crate does no I/O, reads no clock and calls no Windows function: everything it needs is
//! passed in. So the same code can run in the app, in the command line, in tests with recorded data
//! and in a demo for the browser.
//!
//! The way of the data: a source fills a [`model::raw::RawTick`], [`derive`] and [`group`] make a
//! [`model::Snapshot`] from it, [`rules`] add a [`rules::Verdict`], and [`history`] keeps a small
//! part of it for later.

pub mod derive;
pub mod group;
pub mod history;
pub mod model;
pub mod naming;
pub mod replay;
pub mod rules;
pub mod sim;
