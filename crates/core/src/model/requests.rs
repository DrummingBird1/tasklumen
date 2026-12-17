//! Keeps the questions of all consumers until their answers are taken.

use super::{Answer, Consumer, RequestId};
use std::collections::HashMap;

/// The state behind [`super::ProbeSource::request`] and [`super::ProbeSource::take`].
#[derive(Debug, Default)]
pub struct Requests {
    last: u64,
    open: HashMap<RequestId, Open>,
}

#[derive(Debug)]
struct Open {
    consumer: Consumer,
    answer: Option<Answer>,
}

impl Requests {
    pub fn open(&mut self, consumer: Consumer) -> RequestId {
        self.last += 1;
        let id = RequestId(self.last);
        let answer = None;
        self.open.insert(id, Open { consumer, answer });
        id
    }

    /// Stores an answer, in place of an earlier one that nobody has taken yet. It returns who to
    /// wake, or `None` if nobody waits for the answer any more.
    pub fn put(&mut self, id: RequestId, answer: Answer) -> Option<Consumer> {
        let open = self.open.get_mut(&id)?;
        open.answer = Some(answer);
        Some(open.consumer)
    }

    pub fn take(&mut self, id: RequestId) -> Option<Answer> {
        let answer = self.open.get_mut(&id)?.answer.take()?;
        if answer.done {
            self.open.remove(&id);
        }
        Some(answer)
    }

    pub fn cancel(&mut self, id: RequestId) {
        self.open.remove(&id);
    }

    /// Long work asks this from time to time, and stops when nobody waits for it.
    pub fn is_open(&self, id: RequestId) -> bool {
        self.open.contains_key(&id)
    }

    /// Whether somebody waits for the last answer, and it has not come yet.
    pub fn is_unfinished(&self, id: RequestId) -> bool {
        self.open
            .get(&id)
            .is_some_and(|open| open.answer.as_ref().is_none_or(|answer| !answer.done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Found, Refused};

    fn answer(done: bool, ports: usize) -> Answer {
        Answer {
            done,
            result: if ports == 0 {
                Err(Refused::NotFound)
            } else {
                Ok(Found::Ports(Vec::with_capacity(ports)))
            },
        }
    }

    #[test]
    fn answers_grow_until_the_last_one_is_taken() {
        let mut requests = Requests::default();
        let id = requests.open(Consumer::Cli);
        let other = requests.open(Consumer::Window);
        assert_ne!(id, other);
        assert_eq!(requests.take(id), None);
        assert_eq!(requests.put(id, answer(false, 1)), Some(Consumer::Cli));
        assert_eq!(requests.take(id), Some(answer(false, 1)));
        assert_eq!(requests.take(id), None);
        assert!(requests.is_open(id));
        requests.put(id, answer(false, 1));
        assert!(requests.is_unfinished(id));
        requests.put(id, answer(true, 0));
        assert!(!requests.is_unfinished(id) && requests.is_open(id));
        assert_eq!(requests.take(id), Some(answer(true, 0)));
        assert!(!requests.is_open(id) && !requests.is_unfinished(id));
        assert!(requests.is_open(other));
    }

    #[test]
    fn nobody_is_woken_for_a_cancelled_question() {
        let mut requests = Requests::default();
        let id = requests.open(Consumer::Window);
        requests.cancel(id);
        assert_eq!(requests.put(id, answer(true, 1)), None);
        assert_eq!(requests.take(id), None);
    }
}
