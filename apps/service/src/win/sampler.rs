//! The only thread that reads counters. It sleeps as long as nobody wants any.

use super::system::System;
use crate::hub::Hub;
use crate::probe::Probe;
use std::os::windows::io::AsHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use tasklumen_ipc::msg::Streams;
use tasklumen_ipc::win::error::Result as WinResult;
use tasklumen_ipc::win::wait::wait_any;

/// Returns after `is_over` is set and the sampler is woken. Counts nothing any more then.
pub(super) fn run<P: Probe>(
    system: &System<P>,
    hub: &Hub<System<P>>,
    is_over: &AtomicBool,
) -> WinResult<()> {
    let mut counted = Streams::empty();
    let result = loop {
        // First this: whoever wants something new from here on is seen below or wakes us again.
        if let Err(error) = system.counters.reset() {
            break Err(error);
        }
        if is_over.load(Ordering::SeqCst) {
            break Ok(());
        }
        let wanted = hub.wanted();
        if wanted.streams != counted {
            system.probe.measure(wanted.streams);
            counted = wanted.streams;
        }
        if wanted.is_due {
            hub.publish(&system.probe.read());
            continue;
        }
        if let Err(error) = wait_any(&[system.counters.as_handle()], wanted.wait) {
            break Err(error);
        }
    };
    if !counted.is_empty() {
        system.probe.measure(Streams::empty());
    }
    result
}
