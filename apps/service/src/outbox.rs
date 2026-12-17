//! What waits to be sent to one client.
//!
//! Whoever answers a client only puts the answer here and goes on. So a client that does not read
//! makes nobody wait but himself.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tasklumen_ipc::frame::encode;
use tasklumen_ipc::ids::Mono;
use tasklumen_ipc::msg::{Event, Reply};

/// How much can wait for one client.
const ROOM: usize = 4 * 1024 * 1024;
/// How long something that must arrive can wait. After that the client is given up.
const PATIENCE: Duration = Duration::from_secs(5);

/// What the thread that writes to the pipe does next.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Send(Vec<u8>),
    /// Nothing is there now.
    Wait,
    /// The connection is over.
    Close,
}

#[derive(Debug)]
struct Item {
    frame: Vec<u8>,
    /// `None`: a sample. The next one says the same and more, so it can be left out.
    due_since: Option<Mono>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The connection goes on.
    No,
    /// After everything that waits. Said at this moment.
    AfterTheRest(Mono),
    Now,
}

#[derive(Debug)]
struct Outbox {
    items: VecDeque<Item>,
    size: usize,
    /// For the frame that is being sent: since when it has been here.
    on_its_way: Option<Mono>,
    /// Samples that were left out since the last one that was sent.
    left_out: u32,
    end: End,
}

impl Outbox {
    const fn new() -> Self {
        Self {
            items: VecDeque::new(),
            size: 0,
            on_its_way: None,
            left_out: 0,
            end: End::No,
        }
    }

    fn push(&mut self, item: Item) {
        if self.end != End::No {
            return;
        }
        while self.size.saturating_add(item.frame.len()) > ROOM {
            if !self.leave_out_a_sample() {
                match item.due_since {
                    None => self.left_out = self.left_out.saturating_add(1),
                    Some(_) => self.end = End::Now,
                }
                return;
            }
        }
        self.size = self.size.saturating_add(item.frame.len());
        self.items.push_back(item);
    }

    /// The oldest one. `false`: there is none.
    fn leave_out_a_sample(&mut self) -> bool {
        let oldest = self.items.iter().position(|item| item.due_since.is_none());
        let Some(item) = oldest.and_then(|oldest| self.items.remove(oldest)) else {
            return false;
        };
        self.size = self.size.saturating_sub(item.frame.len());
        self.left_out = self.left_out.saturating_add(1);
        true
    }

    fn next(&mut self) -> Next {
        self.on_its_way = None;
        if self.end == End::Now {
            return Next::Close;
        }
        let Some(item) = self.items.front() else {
            return match self.end {
                End::No => Next::Wait,
                _ => Next::Close,
            };
        };
        if item.due_since.is_none() && self.left_out > 0 {
            let samples = std::mem::take(&mut self.left_out);
            // It has no text and no list, so it always fits.
            if let Ok(frame) = encode(0, &Event::Dropped { samples }) {
                return Next::Send(frame);
            }
        }
        let Some(item) = self.items.pop_front() else {
            return Next::Wait;
        };
        self.size = self.size.saturating_sub(item.frame.len());
        self.on_its_way = item.due_since;
        Next::Send(item.frame)
    }

    /// A client that does not read loses samples. One that does not take an answer is given up.
    fn is_overdue(&self, now: Mono) -> bool {
        let waiting = self.items.iter().find_map(|item| item.due_since);
        let closing = match self.end {
            End::AfterTheRest(since) => Some(since),
            _ => None,
        };
        self.on_its_way
            .or(waiting)
            .or(closing)
            .is_some_and(|since| now.since(since) >= PATIENCE)
    }

    fn close(&mut self, now: Mono) {
        if self.end == End::No {
            self.end = End::AfterTheRest(now);
            self.items.retain(|item| item.due_since.is_some());
            self.size = self.items.iter().map(|item| item.frame.len()).sum();
        }
    }
}

/// The outbox of one connection, for all threads.
pub(crate) struct Mailbox {
    outbox: Mutex<Outbox>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Mailbox {
    /// `wake` is called after every change, so that the thread of the connection asks for
    /// [`Mailbox::next`].
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            outbox: Mutex::new(Outbox::new()),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Outbox> {
        self.outbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, frame: Result<Vec<u8>, impl Sized>, due_since: Option<Mono>) {
        match frame {
            Ok(frame) => self.lock().push(Item { frame, due_since }),
            // The types do not allow a message that is too long. If one is, nobody knows any more
            // which answer belongs to which request.
            Err(_) => self.lock().end = End::Now,
        }
        (self.wake)();
    }

    pub(crate) fn reply(&self, now: Mono, seq: u32, reply: &Reply) {
        self.put(encode(seq, reply), Some(now));
    }

    pub(crate) fn event(&self, now: Mono, event: &Event) {
        let can_be_left_out = matches!(event, Event::Sample(_));
        self.put(encode(0, event), (!can_be_left_out).then_some(now));
    }

    /// Ends the connection as soon as the client has got what waits here.
    pub(crate) fn close(&self, now: Mono) {
        self.lock().close(now);
        (self.wake)();
    }

    /// Ends the connection at once.
    pub(crate) fn abort(&self) {
        self.lock().end = End::Now;
        (self.wake)();
    }

    /// Only when the frame before has been sent.
    pub(crate) fn next(&self) -> Next {
        self.lock().next()
    }

    /// Whether the connection should end at once, also if a frame is still on its way.
    pub(crate) fn is_aborted(&self) -> bool {
        self.lock().end == End::Now
    }

    pub(crate) fn is_overdue(&self, now: Mono) -> bool {
        self.lock().is_overdue(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MIB: usize = 1024 * 1024;

    fn sample(size: usize, mark: u8) -> Item {
        Item {
            frame: vec![mark; size],
            due_since: None,
        }
    }

    fn answer(size: usize, mark: u8, now: u64) -> Item {
        Item {
            due_since: Some(Mono(now)),
            ..sample(size, mark)
        }
    }

    /// The first byte of everything that is sent, or "D" and a number for samples that are missing.
    fn all(outbox: &mut Outbox) -> Vec<String> {
        let mut sent = Vec::new();
        while let Next::Send(frame) = outbox.next() {
            let is_dropped = |n| encode(0, &Event::Dropped { samples: n }).unwrap() == frame;
            sent.push(match (1..10).find(|n| is_dropped(*n)) {
                Some(n) => format!("D{n}"),
                None => frame[0].to_string(),
            });
        }
        sent
    }

    #[test]
    fn a_slow_client_loses_the_oldest_samples_and_no_answer() {
        let mut outbox = Outbox::new();
        outbox.push(answer(10, 1, 0));
        for mark in 2..=5 {
            outbox.push(sample(MIB, mark));
        }
        // The last one did not fit, so the first one has gone.
        outbox.push(answer(MIB, 6, 0));
        assert_eq!(all(&mut outbox), ["1", "D2", "4", "5", "6"]);
        outbox.push(sample(1, 7));
        assert_eq!(all(&mut outbox), ["7"]);
        assert_eq!(outbox.size, 0);
    }

    #[test]
    fn a_sample_never_pushes_out_an_answer() {
        let mut outbox = Outbox::new();
        for mark in 1..=4 {
            outbox.push(answer(MIB, mark, 0));
        }
        outbox.push(sample(1, 5));
        assert_eq!(outbox.end, End::No);
        assert_eq!(all(&mut outbox), ["1", "2", "3", "4"]);
        // It is said as soon as there is a sample again.
        outbox.push(sample(1, 6));
        assert_eq!(all(&mut outbox), ["D1", "6"]);
    }

    #[test]
    fn more_answers_than_fit_end_the_connection() {
        let mut outbox = Outbox::new();
        for mark in 1..=5 {
            outbox.push(answer(MIB, mark, 0));
        }
        assert_eq!(outbox.next(), Next::Close);
    }

    #[test]
    fn only_what_must_arrive_becomes_overdue() {
        let mut outbox = Outbox::new();
        outbox.push(sample(1, 1));
        assert_eq!(outbox.next(), Next::Send(vec![1]));
        outbox.push(sample(1, 2));
        assert!(!outbox.is_overdue(Mono(60_000)));
        // The answer waits behind a sample that the client does not read.
        outbox.push(answer(1, 3, 60_000));
        assert!(!outbox.is_overdue(Mono(64_999)));
        assert!(outbox.is_overdue(Mono(65_000)));
        outbox.next();
        assert_eq!(outbox.next(), Next::Send(vec![3]));
        // On its way it is as late as before.
        assert!(outbox.is_overdue(Mono(65_000)));
        assert_eq!(outbox.next(), Next::Wait);
        assert!(!outbox.is_overdue(Mono(65_000)));
    }

    #[test]
    fn the_end_comes_after_the_answers_and_before_the_samples() {
        let mut outbox = Outbox::new();
        outbox.push(sample(1, 1));
        outbox.push(answer(1, 2, 0));
        outbox.close(Mono(0));
        outbox.push(answer(1, 3, 0));
        assert_eq!(all(&mut outbox), ["2"]);
        assert_eq!(outbox.next(), Next::Close);
    }

    #[test]
    fn the_end_does_not_wait_for_a_sample_that_nobody_reads() {
        let mut outbox = Outbox::new();
        outbox.push(sample(1, 1));
        assert_eq!(outbox.next(), Next::Send(vec![1]));
        outbox.close(Mono(1000));
        assert!(!outbox.is_overdue(Mono(5999)));
        assert!(outbox.is_overdue(Mono(6000)));
    }

    #[test]
    fn every_change_wakes_the_thread_that_writes() {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let mailbox = Mailbox::new(move || {
            seen.fetch_add(1, Ordering::Relaxed);
        });
        mailbox.reply(Mono(0), 1, &Reply::Ok);
        mailbox.event(Mono(0), &Event::Stopping);
        mailbox.close(Mono(0));
        assert_eq!(count.load(Ordering::Relaxed), 3);
        assert!(!mailbox.is_aborted());
        mailbox.abort();
        assert_eq!(count.load(Ordering::Relaxed), 4);
        assert!(mailbox.is_aborted());
        assert_eq!(mailbox.next(), Next::Close);
    }
}
