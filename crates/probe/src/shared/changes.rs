//! What Windows reports, on its way to the thread that has to look at it again.

use super::Role;
use std::time::Duration;
use tasklumen_core::model::Mono;

/// Something is different now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// The PC woke up.
    Resumed,
    /// A process runs about which nothing is known yet.
    Processes,
    /// A disk arrived or left.
    Disks,
    /// A drive arrived or left.
    Volumes,
    /// An adapter, an address or a route.
    Network,
    /// Mains or battery, or how full it is.
    Power,
    /// Whether the internet can be reached, or what the connection costs.
    Internet,
    Sessions,
    Services,
    SecurityPrograms,
    /// An update was installed.
    Updates,
}

impl Change {
    pub(crate) fn reader(self) -> Role {
        match self {
            Self::Resumed => Role::Sampler,
            Self::Disks | Self::Volumes | Self::Network | Self::Power => Role::Device,
            Self::Processes
            | Self::Internet
            | Self::Sessions
            | Self::Services
            | Self::SecurityPrograms
            | Self::Updates => Role::Worker,
        }
    }

    /// Windows often reports the same thing several times. The reader looks once, after this time.
    fn settles(self) -> Duration {
        match self {
            Self::Resumed | Self::Processes => Duration::ZERO,
            _ => Duration::from_millis(500),
        }
    }
}

/// Some of the changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes(u32);

impl Changes {
    pub(crate) fn contains(self, change: Change) -> bool {
        self.0 & Self::bit(change) != 0
    }

    pub(crate) fn contains_any(self, changes: &[Change]) -> bool {
        changes.iter().any(|change| self.contains(*change))
    }

    fn with(self, change: Change) -> Self {
        Self(self.0 | Self::bit(change))
    }

    fn bit(change: Change) -> u32 {
        1 << change as u32
    }
}

/// The changes that nobody has looked at, and when each was reported first.
#[derive(Debug, Default)]
pub(super) struct Waiting(Vec<(Change, Mono)>);

impl Waiting {
    /// `true` if it is new, so that the reader has to know.
    pub(super) fn add(&mut self, change: Change, now: Mono) -> bool {
        let new = self.0.iter().all(|(other, _)| *other != change);
        if new {
            self.0.push((change, now));
        }
        new
    }

    /// Takes everything that this thread has to look at now.
    pub(super) fn take(&mut self, reader: Role, now: Mono) -> Changes {
        let mut taken = Changes::default();
        self.0.retain(|(change, since)| {
            let ripe = change.reader() == reader && now >= since.plus(change.settles());
            if ripe {
                taken = taken.with(*change);
            }
            !ripe
        });
        taken
    }

    /// When the thread has to look again.
    pub(super) fn next(&self, reader: Role) -> Option<Mono> {
        self.0
            .iter()
            .filter(|(change, _)| change.reader() == reader)
            .map(|(change, since)| since.plus(change.settles()))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_reports_in_a_short_time_cause_one_look() {
        let mut waiting = Waiting::default();
        assert!(waiting.add(Change::Disks, Mono(1000)));
        assert!(!waiting.add(Change::Disks, Mono(1400)));
        assert_eq!(waiting.next(Role::Device), Some(Mono(1500)));
        assert_eq!(waiting.take(Role::Device, Mono(1499)), Changes::default());
        let taken = waiting.take(Role::Device, Mono(1500));
        assert!(taken.contains(Change::Disks) && !taken.contains(Change::Volumes));
        assert_eq!(waiting.next(Role::Device), None);
        // What comes later is something new.
        assert!(waiting.add(Change::Disks, Mono(1600)));
    }

    #[test]
    fn each_thread_takes_only_what_is_for_it() {
        let mut waiting = Waiting::default();
        waiting.add(Change::Resumed, Mono(0));
        waiting.add(Change::Sessions, Mono(0));
        assert_eq!(waiting.take(Role::Device, Mono(9000)), Changes::default());
        let taken = waiting.take(Role::Sampler, Mono(0));
        assert!(taken.contains_any(&[Change::Disks, Change::Resumed]));
        assert_eq!(waiting.next(Role::Sampler), None);
        assert_eq!(waiting.next(Role::Worker), Some(Mono(500)));
    }
}
