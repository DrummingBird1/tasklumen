//! The threads that serve clients.

use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;
use std::time::Duration;

/// Counts them, so that the service can end after the last one.
#[derive(Debug, Default)]
pub(super) struct Threads {
    running: Mutex<usize>,
    ended: Condvar,
}

impl Threads {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// After an error `work` has been dropped without having run.
    pub(super) fn start(
        self: &Arc<Self>,
        name: &str,
        work: impl FnOnce() + Send + 'static,
    ) -> io::Result<()> {
        let running = Running::new(self.clone());
        Builder::new().name(name.to_owned()).spawn(move || {
            work();
            drop(running);
        })?;
        Ok(())
    }

    /// Whether all of them have ended before the time was over.
    pub(super) fn wait(&self, time: Duration) -> bool {
        let result = self
            .ended
            .wait_timeout_while(self.lock(), time, |running| *running > 0);
        let (running, _) = result.unwrap_or_else(PoisonError::into_inner);
        *running == 0
    }
}

struct Running(Arc<Threads>);

impl Running {
    fn new(threads: Arc<Threads>) -> Self {
        let mut running = threads.lock();
        *running = running.saturating_add(1);
        drop(running);
        Self(threads)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = self.0.lock();
        *running = running.saturating_sub(1);
        self.0.ended.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn the_last_one_is_waited_for() {
        let threads = Arc::new(Threads::default());
        assert!(threads.wait(Duration::ZERO));
        let (first, wait_first) = channel::<()>();
        let (second, wait_second) = channel::<()>();
        for wait in [wait_first, wait_second] {
            let work = move || assert!(wait.recv().is_err());
            threads.start("test", work).unwrap();
        }
        assert!(!threads.wait(Duration::from_millis(1)));
        drop(first);
        assert!(!threads.wait(Duration::from_millis(50)));
        drop(second);
        assert!(threads.wait(Duration::from_secs(30)));
    }
}
