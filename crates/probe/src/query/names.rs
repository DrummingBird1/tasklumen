//! The names of users.
//!
//! For a user of a company, Windows can ask another PC, which may never answer. So this happens on
//! a thread of its own, one name after the other, and nobody waits long for it.

use crate::win::query::user_name;
use parking_lot::{Condvar, Mutex};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tasklumen_core::model::{Sig, Why};

type Lookup = fn(&[u8]) -> Result<Option<String>, Why>;

#[derive(Clone, Debug)]
enum Name {
    AskedAt(Instant),
    Known(Sig<Arc<str>>),
}

#[derive(Debug, Default)]
struct State {
    names: HashMap<Vec<u8>, Name>,
    waiting: VecDeque<Vec<u8>>,
    /// There is a thread that answers.
    at_work: bool,
}

#[derive(Debug)]
struct Names {
    state: Mutex<State>,
    news: Condvar,
    lookup: Lookup,
}

impl Names {
    /// A name of this PC comes at once, and one from a company nearly always.
    const FIRST_WAIT: Duration = Duration::from_millis(50);
    const PATIENCE: Duration = Duration::from_secs(5);

    fn new(lookup: Lookup) -> Self {
        Self {
            state: Mutex::default(),
            news: Condvar::new(),
            lookup,
        }
    }

    /// `NotSampledYet`: ask again later.
    fn get(self: &Arc<Self>, user: &[u8]) -> Sig<Arc<str>> {
        let mut state = self.state.lock();
        if !state.names.contains_key(user) {
            let asked = Name::AskedAt(Instant::now());
            state.names.insert(user.to_vec(), asked);
            state.waiting.push_back(user.to_vec());
            if !state.at_work {
                let names = self.clone();
                let thread = thread::Builder::new().name("names".into());
                state.at_work = thread.spawn(move || names.work()).is_ok();
            }
            let end = Instant::now().checked_add(Self::FIRST_WAIT);
            while matches!(state.names.get(user), Some(Name::AskedAt(_))) {
                let Some(end) = end else { break };
                if self.news.wait_until(&mut state, end).timed_out() {
                    break;
                }
            }
        }
        match state.names.get(user) {
            Some(Name::Known(name)) => name.clone(),
            Some(Name::AskedAt(at)) if at.elapsed() >= Self::PATIENCE => {
                Sig::Unavailable(Why::SourceFailed)
            }
            _ => Sig::Unavailable(Why::NotSampledYet),
        }
    }

    /// The thread ends when there is nothing more to ask.
    fn work(&self) {
        loop {
            let mut state = self.state.lock();
            let Some(user) = state.waiting.pop_front() else {
                state.at_work = false;
                return;
            };
            drop(state);
            let name = match (self.lookup)(&user) {
                Ok(Some(name)) => Sig::Value(name.into()),
                // The user was removed.
                Ok(None) => Sig::Unavailable(Why::NotSupported),
                Err(why) => Sig::Unavailable(why),
            };
            self.state.lock().names.insert(user, Name::Known(name));
            self.news.notify_all();
        }
    }
}

/// The name of this user, see [`crate::win::Account::user`]. `NotSampledYet`: ask again later.
pub(crate) fn name_of(user: &[u8]) -> Sig<Arc<str>> {
    static NAMES: std::sync::LazyLock<Arc<Names>> =
        std::sync::LazyLock::new(|| Arc::new(Names::new(user_name)));
    NAMES.get(user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_does_not_come_keeps_nobody_waiting() {
        fn slow(user: &[u8]) -> Result<Option<String>, Why> {
            if user == [1] {
                thread::sleep(Duration::from_millis(300));
            }
            Ok((user != [3]).then(|| format!("{user:?}")))
        }
        // Asks again until the name comes. A busy machine may start a thread late, so this does
        // not count on the first wait.
        fn later(names: &Arc<Names>, user: &[u8]) -> Sig<Arc<str>> {
            let asked = Instant::now();
            loop {
                let name = names.get(user);
                if name != Sig::Unavailable(Why::NotSampledYet)
                    || asked.elapsed() > Duration::from_secs(5)
                {
                    return name;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        let names = Arc::new(Names::new(slow));
        let start = Instant::now();
        assert_eq!(names.get(&[1]), Sig::Unavailable(Why::NotSampledYet));
        assert!(start.elapsed() < Duration::from_millis(250));
        // The others wait behind it, and come later.
        assert_eq!(names.get(&[2]), Sig::Unavailable(Why::NotSampledYet));
        assert_eq!(later(&names, &[1]), Sig::Value("[1]".into()));
        assert_eq!(later(&names, &[2]), Sig::Value("[2]".into()));
        // The thread ends when nothing waits; a new one answers the next name.
        let idle = Instant::now();
        while names.state.lock().at_work && idle.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!names.state.lock().at_work);
        assert_eq!(later(&names, &[3]), Sig::Unavailable(Why::NotSupported));
    }
}
