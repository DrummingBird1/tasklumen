//! Lets clients in, and ends when nobody needs the service any more.

use super::connection;
use super::log::Log;
use super::sampler;
use super::system::System;
use super::threads::Threads;
use crate::audit::Record;
use crate::hub::Hub;
use crate::outbox::Mailbox;
use crate::probe::Probe;
use std::os::windows::io::AsHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::names::event;
use tasklumen_ipc::win::error::{Context, Result as WinResult};
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::server::{Listener, Pipe, Waiting};
use tasklumen_ipc::win::wait::wait_any;

/// Ends of the pipe that wait for the next clients. So several can come at the same time.
const LISTENING: usize = 4;
/// How long clients have time to read that the service stops.
const GOODBYE: Duration = Duration::from_secs(1);
/// Between two looks at what is still going on.
const PAUSE: Duration = Duration::from_millis(250);

/// What the threads of all connections use.
pub(super) struct Shared<P: Probe> {
    pub(super) hub: Arc<Hub<System<P>>>,
    pub(super) install: Install,
    /// Those that answer clients, and the sampler.
    pub(super) threads: Arc<Threads>,
}

pub(super) struct Server<P: Probe> {
    shared: Arc<Shared<P>>,
    system: Arc<System<P>>,
    listener: Listener,
    ends: Vec<Waiting>,
    /// The sampler ends when this is set.
    is_over: Arc<AtomicBool>,
}

impl<P: Probe> Server<P> {
    /// When this returns, clients can connect.
    pub(super) fn start(
        mut listener: Listener,
        install: Install,
        version: BStr<32>,
        probe: P,
        log: Arc<Log>,
    ) -> WinResult<Self> {
        let mut ends = Vec::new();
        for _ in 0..LISTENING {
            ends.push(listener.listen()?);
        }
        let available = probe.available();
        let system = Arc::new(System::new(probe, log)?);
        let hub = Arc::new(Hub::new(system.clone(), version, available));
        let server = Self {
            shared: Arc::new(Shared {
                hub: hub.clone(),
                install,
                threads: Arc::default(),
            }),
            system: system.clone(),
            listener,
            ends,
            is_over: Arc::default(),
        };
        let is_over = server.is_over.clone();
        let sample = move || {
            if let Err(error) = sampler::run(&system, &hub, &is_over) {
                system.log.push(failed(error));
            }
        };
        server
            .shared
            .threads
            .start("counters", sample)
            .context("start the thread for the counters")?;
        Ok(server)
    }

    pub(super) fn hub(&self) -> &Arc<Hub<System<P>>> {
        &self.shared.hub
    }

    /// Returns when `stop` is set, or when the service has not been needed for a while.
    pub(super) fn serve(&mut self, stop: &Event) -> WinResult<()> {
        loop {
            let tick = self.shared.hub.tick();
            if tick.stop {
                return Ok(());
            }
            // Perhaps there was no room for one before.
            let result = self.listen();
            if self.ends.is_empty() {
                // Nobody could reach us any more.
                result?;
            }
            let mut objects = vec![stop.as_handle()];
            objects.extend(self.ends.iter().map(AsHandle::as_handle));
            let place = match wait_any(&objects, Some(tick.again))? {
                None => continue,
                Some(signalled) => match signalled.checked_sub(1) {
                    None => return Ok(()),
                    Some(place) => place,
                },
            };
            // The others keep their order. Windows names the first one that is ready, so nobody
            // is passed over by those who come later.
            let end = self.ends.remove(place);
            // The next client finds an end before we look at this one. If all are in use, there
            // is one again when this one has been turned away.
            let _ = self.listen();
            if let Ok(pipe) = end.accept() {
                self.let_in(pipe);
            }
        }
    }

    /// Until as many ends wait as should.
    fn listen(&mut self) -> WinResult<()> {
        while self.ends.len() < LISTENING {
            self.ends.push(self.listener.listen()?);
        }
        Ok(())
    }

    fn let_in(&self, pipe: Pipe) {
        let Ok(wake) = Event::unnamed().map(Arc::new) else {
            return;
        };
        let mailbox = Arc::new(Mailbox::new({
            let wake = wake.clone();
            move || {
                // It fails only if the handle were wrong, and then the service ends by itself.
                let _ = wake.set();
            }
        }));
        // All whose session is not known have the share of one.
        let session = pipe.client_session().unwrap_or(u32::MAX);
        let Some(id) = self.shared.hub.arrive(session, mailbox.clone()) else {
            return;
        };
        let shared = self.shared.clone();
        let serve = move || connection::run(&shared, pipe, id, &mailbox, &wake);
        if self.shared.threads.start("client", serve).is_err() {
            self.shared.hub.left(id);
        }
    }

    /// Says goodbye and waits for everything that has begun, but not longer than `patience`.
    /// `wait` is called again and again meanwhile.
    pub(super) fn stop(mut self, patience: Duration, mut wait: impl FnMut()) {
        self.ends.clear();
        self.shared.hub.stop();
        self.is_over.store(true, Ordering::SeqCst);
        let _ = self.system.counters.set();
        let began = Instant::now();
        while !self.shared.threads.wait(PAUSE) && began.elapsed() < patience {
            if began.elapsed() >= GOODBYE {
                self.shared.hub.abort_all();
            }
            wait();
        }
    }
}

pub(super) fn failed(error: impl std::fmt::Display) -> Record {
    Record::new(event::Event::Failed).with("error", error)
}

#[cfg(test)]
mod tests;
