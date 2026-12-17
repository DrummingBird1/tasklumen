//! A drive that Windows needs is almost full.

use super::{
    ActionId, Arg, ArgName, Args, Picture, Proof, ReasonId, SettingsLink, VariantId,
    candidate::{Candidate, Choice, Span, beyond_for, bytes},
    reading::{Now, Seen},
    thresholds::{GB, MB},
    track::Clock,
};
use crate::model::{Mono, Sig, SignalId, VolumeSample};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[SignalId::VolMap, SignalId::VolFree, SignalId::VolTotal];

#[derive(Clone, Debug, Default)]
pub(super) struct SpaceRule {
    seen: Seen,
    drives: Vec<Drive>,
    choice: Choice<char>,
}

/// Free space changes slowly, and a missing number of seconds says nothing. So readings are
/// counted here, and not time.
#[derive(Clone, Debug)]
struct Drive {
    letter: char,
    windows: bool,
    /// Bytes at the last reading that worked.
    free: f64,
    size: Option<f64>,
    low: Streak,
    full: Streak,
}

#[derive(Clone, Copy, Debug, Default)]
struct Streak {
    /// Since when it has counted.
    since: Option<Mono>,
    /// How many readings in a row say that this should change.
    others: u32,
}

impl SpaceRule {
    pub(super) fn tick(&mut self, now: &Now<'_>) -> Option<Candidate> {
        if self.seen.again(now.frame.vols.at, now.clock).is_some() {
            self.read(now);
        }
        let drives = self.drives.iter();
        let found = drives.filter_map(|drive| Some((drive.letter, drive.find(now)?)));
        self.choice.of(&now.limits.rank, found.collect())
    }

    fn read(&mut self, now: &Now<'_>) {
        let vols = now.frame.vols.get().map_or(&[][..], |vols| vols);
        let needed = |vol: &&VolumeSample| vol.windows || vol.pagefile;
        let mut before = std::mem::take(&mut self.drives);
        if now.frame.vols.get().is_none() {
            // The drives are still there. Only nobody knows how full they are.
            before.iter_mut().for_each(|drive| drive.read(now, None));
            self.drives = before;
            return;
        }
        self.drives = vols
            .iter()
            .filter(needed)
            .map(|vol| {
                let place = before.iter().position(|drive| drive.letter == vol.letter);
                let mut drive = match place {
                    Some(place) => before.swap_remove(place),
                    None => Drive::new(vol.letter),
                };
                drive.windows = vol.windows;
                let number = |value: Sig<u64>| value.into_value().map(|value| value as f64);
                drive.size = number(vol.total).or(drive.size);
                drive.read(now, number(vol.free));
                drive
            })
            .collect();
        // On a tie the first one counts.
        self.drives
            .sort_by_key(|drive| (!drive.windows, drive.letter));
    }
}

impl Drive {
    fn new(letter: char) -> Self {
        Self {
            letter,
            windows: false,
            free: 0.,
            size: None,
            low: Streak::default(),
            full: Streak::default(),
        }
    }

    fn read(&mut self, now: &Now<'_>, free: Option<f64>) {
        let limits = &now.limits.r10;
        let clock = now.clock;
        let Some(free) = free else {
            // Once can be bad luck.
            self.low.lose(2);
            self.full.lose(2);
            return;
        };
        self.free = free;
        let (least, enough) = (limits.full_gb * GB, limits.full_gb_exit * GB);
        self.full.read(clock, free < least, free > enough, 1);
        match self.size {
            Some(size) => {
                let least = limits.floor(size);
                let enough = limits.exit_factor * least;
                self.low.read(clock, free < least, free > enough, 2);
            }
            None => self.low.lose(2),
        }
    }

    fn find(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r10;
        let free = (ArgName::Free, bytes(self.free));
        let drive = (ArgName::Drive, Arg::Drive(self.letter));
        let open = ActionId::OpenSettings(SettingsLink::StorageSense);
        let floor = self.size.map(|size| limits.floor(size));
        let (since, least, mut found) = if let Some(since) = self.full.since {
            let severity = if self.free < limits.fullest_mb * MB {
                limits.fullest_severity
            } else {
                limits.full_severity
            };
            let (variant, args) = (VariantId::SpaceCritical, Args::from([drive, free]));
            let span = Span::reported(since);
            let mut found = Candidate::new(variant, args, severity, limits.confidence, span);
            found.proof = Some(Proof {
                reason: if self.windows {
                    ReasonId::Space
                } else {
                    ReasonId::SpaceMemory
                },
                args: Args::default(),
                second: None,
                picture: floor.map_or(Picture::None, |floor| Picture::Pair {
                    now: bytes(self.free),
                    good: bytes(floor),
                }),
            });
            (since, limits.full_gb * GB, found)
        } else {
            let since = self.low.since?;
            let total = (ArgName::Total, bytes(self.size?));
            let args = Args::from([drive, free, total]);
            let (variant, severity) = (VariantId::SpaceLow, limits.low_severity);
            let span = Span::reported(since);
            let found = Candidate::new(variant, args, severity, limits.confidence, span).also();
            (since, floor?, found)
        };
        let seconds = now.clock.since(since) / 1000;
        let seconds = seconds.try_into().unwrap_or(u32::MAX);
        let line = beyond_for(SignalId::VolFree, bytes(self.free), bytes(least), seconds);
        found.evidence.push(line);
        Some(found.opens(open))
    }
}

impl Streak {
    /// `needed`: so many readings in a row begin it, and as many end it.
    fn read(&mut self, clock: Clock, enter: bool, exit: bool, needed: u32) {
        let changes = if self.since.is_some() { exit } else { enter };
        self.others = if changes { self.others + 1 } else { 0 };
        if self.others >= needed {
            self.since = match self.since {
                Some(_) => None,
                None => Some(clock.now),
            };
            self.others = 0;
        }
    }

    /// There was no reading.
    fn lose(&mut self, needed: u32) {
        self.others += 1;
        if self.since.is_none() {
            self.others = 0;
        } else if self.others >= needed {
            *self = Self::default();
        }
    }
}
