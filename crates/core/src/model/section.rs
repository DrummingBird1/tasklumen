//! Values with the time of their reading, because not everything is read equally often.

use super::{Mono, Sig, Why};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One part of a snapshot. Parts that did not change are shared with the snapshot before.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Sec<T> {
    pub at: Mono,
    pub data: Sig<Arc<T>>,
}

impl<T> Clone for Sec<T> {
    fn clone(&self) -> Self {
        Self {
            at: self.at,
            data: self.data.clone(),
        }
    }
}

impl<T> Sec<T> {
    pub fn new(at: Mono, data: T) -> Self {
        Self {
            at,
            data: Sig::Value(Arc::new(data)),
        }
    }

    pub fn missing(at: Mono, why: Why) -> Self {
        Self {
            at,
            data: Sig::Unavailable(why),
        }
    }

    pub fn get(&self) -> Option<&T> {
        self.data.value().map(|data| &**data)
    }

    /// One value out of this part. If the part is missing, so is the value, for the same reason.
    pub fn read<U>(&self, value: impl FnOnce(&T) -> Sig<U>) -> Sig<U> {
        match &self.data {
            Sig::Value(data) => value(data),
            Sig::Unavailable(why) => Sig::Unavailable(*why),
        }
    }
}

/// A value that another collector fills than the rest of its part, or at another period. It has a
/// time of its own, so that a fresh part cannot hide a value that stopped.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timed<T> {
    pub at: Mono,
    pub val: Sig<T>,
}

impl<T> Timed<T> {
    pub fn new(at: Mono, value: T) -> Self {
        Self {
            at,
            val: Sig::Value(value),
        }
    }

    pub fn missing(at: Mono, why: Why) -> Self {
        Self {
            at,
            val: Sig::Unavailable(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_part_gives_its_reason_for_every_value_in_it() {
        let part: Sec<Sig<u32>> = Sec::missing(Mono(1), Why::Paused);
        assert_eq!(part.read(|value| *value), Sig::Unavailable(Why::Paused));
        assert_eq!(part.get(), None);
        let part = Sec::new(Mono(1), Sig::Value(7));
        assert_eq!(part.read(|value| *value), Sig::Value(7));
    }
}
