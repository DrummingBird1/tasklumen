//! Wakes everybody who waits for new data.

use super::Consumer;
use async_channel::{Receiver, Sender, TrySendError, bounded};

/// The channels behind [`super::ProbeSource::subscribe`].
#[derive(Debug, Default)]
pub struct Subscribers(Vec<(Consumer, Sender<()>)>);

impl Subscribers {
    pub fn subscribe(&mut self, consumer: Consumer) -> Receiver<()> {
        // One place is enough: a wake-up that still waits there stands for everything since then.
        let (sender, receiver) = bounded(1);
        self.0.push((consumer, sender));
        receiver
    }

    /// There is a new snapshot.
    pub fn wake_all(&mut self) {
        self.wake(|_| true);
    }

    /// An answer came that only this consumer asked for.
    pub fn wake_one(&mut self, consumer: Consumer) {
        self.wake(|other| other == consumer);
    }

    fn wake(&mut self, wanted: impl Fn(Consumer) -> bool) {
        self.0.retain(|(consumer, sender)| {
            !wanted(*consumer) || !matches!(sender.try_send(()), Err(TrySendError::Closed(())))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_is_woken_once_however_much_is_new() {
        let mut subscribers = Subscribers::default();
        let window = subscribers.subscribe(Consumer::Window);
        let widget = subscribers.subscribe(Consumer::Widget);
        subscribers.wake_all();
        subscribers.wake_all();
        for receiver in [&window, &widget] {
            assert!(receiver.try_recv().is_ok());
            assert!(receiver.try_recv().is_err());
        }
        subscribers.wake_one(Consumer::Widget);
        assert!(window.try_recv().is_err());
        assert!(widget.try_recv().is_ok());
    }

    #[test]
    fn who_left_is_forgotten() {
        let mut subscribers = Subscribers::default();
        let window = subscribers.subscribe(Consumer::Window);
        drop(subscribers.subscribe(Consumer::Flyout));
        subscribers.wake_all();
        assert_eq!(subscribers.0.len(), 1);
        assert!(window.try_recv().is_ok());
    }
}
