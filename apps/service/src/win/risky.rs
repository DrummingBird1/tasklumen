//! Calls of Windows that may never return.
//!
//! Some questions go to a driver or to another PC, and a thread that waits there cannot be ended.
//! So each of them gets a thread of its own, which is left behind if it takes too long.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;
use std::time::Duration;

/// How many threads may be left behind at the same time.
const MOST: usize = 2;
/// One that was left behind a moment ago may be about to end.
const GRACE: Duration = Duration::from_millis(100);
/// How many answers can wait.
const AHEAD: usize = 16;

/// Questions of one kind, one after the other.
#[derive(Debug, Default)]
pub(super) struct Risky {
    turn: Mutex<()>,
    left: Arc<Left>,
}

/// The threads that were left behind and have not ended.
#[derive(Debug, Default)]
struct Left {
    count: Mutex<usize>,
    ended: Condvar,
}

impl Left {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn has_room(&self) -> bool {
        let result = self
            .ended
            .wait_timeout_while(self.lock(), GRACE, |count| *count >= MOST);
        let (count, _) = result.unwrap_or_else(PoisonError::into_inner);
        *count < MOST
    }
}

impl Risky {
    /// Runs `work`, which sends its answers. It should end when nobody takes them any more.
    ///
    /// `None`: too many threads are stuck, or Windows has no other one.
    pub(super) fn begin<T: Send + 'static>(
        &self,
        work: impl FnOnce(&SyncSender<T>) + Send + 'static,
    ) -> Option<Answers<'_, T>> {
        let turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.left.has_room() {
            return None;
        }
        let (sender, receiver) = sync_channel(AHEAD);
        let is_over = Arc::new(AtomicBool::new(false));
        let answers = Answers {
            receiver,
            is_over: is_over.clone(),
            left: self.left.clone(),
            _turn: turn,
        };
        let left = self.left.clone();
        let thread = Builder::new().name("question".into()).spawn(move || {
            work(&sender);
            let mut count = left.lock();
            // If somebody has given us up, we count no longer.
            if is_over.swap(true, Ordering::SeqCst) {
                *count = count.saturating_sub(1);
                left.ended.notify_all();
            }
        });
        if thread.is_err() {
            answers.is_over.store(true, Ordering::SeqCst);
            return None;
        }
        Some(answers)
    }

    /// For a question with one answer. `None` also if it did not come in time.
    pub(super) fn ask<T: Send + 'static>(
        &self,
        time: Duration,
        question: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let answers = self.begin(move |sender| {
            // Nobody may be waiting any more.
            let _ = sender.send(question());
        })?;
        match answers.next(time) {
            Answer::Here(answer) => Some(answer),
            Answer::Over | Answer::Late => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer<T> {
    Here(T),
    /// There are no more.
    Over,
    /// It has not come in time. Nothing will come after it.
    Late,
}

/// Gives the thread up when it is dropped.
#[derive(Debug)]
pub(super) struct Answers<'a, T> {
    receiver: Receiver<T>,
    is_over: Arc<AtomicBool>,
    left: Arc<Left>,
    _turn: MutexGuard<'a, ()>,
}

impl<T> Answers<'_, T> {
    pub(super) fn next(&self, time: Duration) -> Answer<T> {
        match self.receiver.recv_timeout(time) {
            Ok(answer) => Answer::Here(answer),
            Err(RecvTimeoutError::Disconnected) => Answer::Over,
            Err(RecvTimeoutError::Timeout) => Answer::Late,
        }
    }
}

impl<T> Drop for Answers<'_, T> {
    fn drop(&mut self) {
        let mut count = self.left.lock();
        if !self.is_over.swap(true, Ordering::SeqCst) {
            *count = count.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    const LONG: Duration = Duration::from_secs(30);
    const SHORT: Duration = Duration::from_millis(20);

    #[test]
    fn answers_come_one_by_one_and_end() {
        let risky = Risky::default();
        for _ in 0..50 {
            let numbers = risky.begin(|sender| (0..40).for_each(|n| sender.send(n).unwrap()));
            let numbers = numbers.unwrap();
            for n in 0..40 {
                assert_eq!(numbers.next(LONG), Answer::Here(n));
            }
            assert_eq!(numbers.next(LONG), Answer::Over);
        }
        assert_eq!(risky.ask(LONG, || 7), Some(7));
    }

    #[test]
    fn two_that_are_stuck_are_enough() {
        let risky = Risky::default();
        let stuck = || {
            let (release, wait) = channel::<()>();
            let answer = risky.ask(SHORT, move || wait.recv().is_err());
            assert_eq!(answer, None);
            release
        };
        let first = stuck();
        assert_eq!(risky.ask(LONG, || 1), Some(1));
        let second = stuck();
        assert_eq!(risky.ask(LONG, || 2), None);
        // One of them comes back, and then questions are possible again.
        drop(first);
        let answer = (0..100).find_map(|_| risky.ask(LONG, || 3));
        assert_eq!(answer, Some(3));
        drop(second);
    }

    #[test]
    fn whoever_has_heard_enough_can_go() {
        let risky = Risky::default();
        for _ in 0..20 {
            let endless = risky.begin(|sender| while sender.send(()).is_ok() {});
            assert_eq!(endless.unwrap().next(LONG), Answer::Here(()));
        }
    }
}
