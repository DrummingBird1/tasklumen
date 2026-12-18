//! Writes to the event log, on a thread of its own. Whoever has something to say never waits for
//! Windows.

use crate::audit::Record;
use std::collections::VecDeque;
use std::fmt::Display;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use tasklumen_ipc::names::event::Event;
use tasklumen_ipc::win::event_log::EventLog;

/// How many entries can wait.
const ROOM: usize = 500;

#[derive(Debug, Default)]
pub(super) struct Log {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    records: VecDeque<Record>,
    /// Those that did not fit.
    lost: u32,
    /// Nothing more will come.
    is_over: bool,
}

impl Log {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn push(&self, record: Record) {
        let mut state = self.lock();
        if state.records.len() < ROOM {
            state.records.push_back(record);
        } else {
            state.lost = state.lost.saturating_add(1);
        }
        self.changed.notify_one();
    }

    /// The thread ends when it has written what is there.
    pub(super) fn finish(&self) {
        self.lock().is_over = true;
        self.changed.notify_one();
    }

    /// The work of the thread.
    pub(super) fn run(&self) {
        let mut log = None;
        self.write_with(|record| {
            // The service of the event log can have been restarted since. Then a new handle helps.
            for _ in 0..2 {
                if log.is_none() {
                    log = EventLog::open().ok();
                }
                if log.as_ref().is_some_and(|log| write(log, record)) {
                    return;
                }
                log = None;
            }
        });
    }

    /// What has not been written yet.
    #[cfg(test)]
    pub(super) fn records(&self) -> Vec<Record> {
        self.lock().records.iter().cloned().collect()
    }

    fn write_with(&self, mut write: impl FnMut(&Record)) {
        loop {
            let state = self.lock();
            let is_idle = |state: &mut State| state.records.is_empty() && !state.is_over;
            let waited = self.changed.wait_while(state, is_idle);
            let mut state = waited.unwrap_or_else(PoisonError::into_inner);
            let records = std::mem::take(&mut state.records);
            let lost = std::mem::take(&mut state.lost);
            let is_over = state.is_over;
            drop(state);

            records.iter().for_each(&mut write);
            if lost > 0 {
                write(&Record::new(Event::Degraded).with("entries left out", lost));
            }
            if is_over {
                return;
            }
        }
    }
}

fn write(log: &EventLog, record: &Record) -> bool {
    let lines = record.lines.iter();
    let lines: Vec<_> = lines
        .map(|(name, value)| (*name, value as &dyn Display))
        .collect();
    let result = log.write(record.event, &lines, record.user.as_ref());
    result.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    #[test]
    fn everything_is_written_in_order_and_what_did_not_fit_is_counted() {
        let log = Arc::new(Log::default());
        for number in 0..ROOM + 3 {
            log.push(Record::new(Event::Grant).with("n", number));
        }
        let (sender, written) = channel();
        let thread = std::thread::spawn({
            let log = log.clone();
            move || log.write_with(|record| sender.send(record.clone()).unwrap())
        });
        for number in 0..ROOM {
            let expected = Record::new(Event::Grant).with("n", number);
            assert_eq!(written.recv(), Ok(expected));
        }
        let lost = Record::new(Event::Degraded).with("entries left out", 3);
        assert_eq!(written.recv(), Ok(lost));

        // The last words are still written.
        log.push(Record::new(Event::GrantEnded));
        log.finish();
        thread.join().unwrap();
        assert_eq!(written.recv(), Ok(Record::new(Event::GrantEnded)));
        assert!(written.recv().is_err());
    }
}
