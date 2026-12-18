//! How much one client, one user and one session can ask for.
//!
//! Everybody on the PC can open the pipe. Nobody can use it up for the others.

use std::collections::VecDeque;
use std::time::Duration;
use tasklumen_ipc::ids::Mono;

/// Ends of the pipe that are in use. Windows allows 64, and four always wait for the next client.
pub(crate) const CONNECTIONS: usize = 60;
/// Connections of one session that have not said anything yet.
pub(crate) const SILENT: usize = 2;
/// How long one of them has time to say something.
pub(crate) const SILENCE: Duration = Duration::from_secs(2);
/// New connections of one session within a second.
pub(crate) const ARRIVALS: usize = 20;
/// Connections of one user. One more is kept free for the program that approves.
pub(crate) const PER_USER: usize = 4;
/// Requests of one connection within a second.
pub(crate) const REQUESTS: usize = 50;
/// How long a connection that asks more often has to wait before we read on.
pub(crate) const REST: Duration = Duration::from_millis(20);
/// Commits with one approval within a second.
pub(crate) const COMMITS: usize = 1;
pub(crate) const OPEN_PLANS: usize = 8;
/// Processes that all open plans of one connection hold together.
pub(crate) const PINNED: usize = 256;

/// At most `N` times within one second.
#[derive(Debug)]
pub(crate) struct Rate<const N: usize>(VecDeque<Mono>);

impl<const N: usize> Rate<N> {
    const WINDOW: Duration = Duration::from_secs(1);

    pub(crate) const fn new() -> Self {
        Self(VecDeque::new())
    }

    /// Counts only what it allows, so somebody who waits a second can go on.
    pub(crate) fn allows(&mut self, now: Mono) -> bool {
        let allowed = !self.is_used_up(now);
        if allowed {
            self.0.push_back(now);
        }
        allowed
    }

    fn is_used_up(&mut self, now: Mono) -> bool {
        self.forget(now);
        self.0.len() >= N
    }

    /// Nothing has happened for a second, so this value is the same as a new one.
    pub(crate) fn is_unused(&mut self, now: Mono) -> bool {
        self.forget(now);
        self.0.is_empty()
    }

    fn forget(&mut self, now: Mono) {
        while let Some(first) = self.0.front()
            && now.since(*first) >= Self::WINDOW
        {
            self.0.pop_front();
        }
    }
}

/// Whether one more connection of a user fits. `normal` and `approvers` are those that he has.
///
/// The place that is kept free is for one approver only. Further ones count like everybody else.
pub(crate) fn has_room(normal: usize, approvers: usize, is_approver: bool) -> bool {
    let shared = normal.saturating_add(approvers.saturating_sub(1));
    (is_approver && approvers == 0) || shared < PER_USER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_counts_the_last_second_only() {
        let mut rate = Rate::<2>::new();
        assert!(rate.allows(Mono(1000)));
        assert!(rate.allows(Mono(1900)));
        for now in [1900, 1950, 1999] {
            assert!(!rate.allows(Mono(now)));
        }
        // The first one is a second ago, the second one is not.
        assert!(rate.allows(Mono(2000)));
        assert!(!rate.allows(Mono(2899)));
        assert!(rate.allows(Mono(2900)));
        assert!(!rate.is_unused(Mono(3899)));
        assert!(rate.is_unused(Mono(3900)));
    }

    #[test]
    fn four_programs_of_a_user_and_the_one_that_approves() {
        assert!(has_room(3, 0, false));
        assert!(!has_room(4, 0, false));
        assert!(has_room(4, 0, true));
        assert!(!has_room(4, 1, true));
        // The kept place is not there for anybody else, and an approver does not take another one.
        assert!(has_room(3, 1, false));
        assert!(!has_room(4, 1, false));
        assert!(has_room(2, 2, true));
        assert!(!has_room(3, 2, false));
    }
}
