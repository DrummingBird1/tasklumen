//! Decides whether an app may be named.
//!
//! Every way to a [`Subject`] is in this file. So no rule can name an app without the evidence
//! that is checked here.

use super::{
    Arg, Hold,
    condition::{Condition, part},
    reading::Now,
    thresholds::Names,
    track::{Clock, Track},
};
use crate::model::{
    AppKey, Cadence, GroupId, Mono, Sig, Title, fresh_enough_to_name as fresh_enough,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How well the measurements support the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    /// Something else than the resource itself was measured. The sentence says "appears to be".
    Likely,
    /// The resource itself was measured for each process, and this app clearly leads.
    Named,
}

/// The app that a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    group: GroupId,
    level: Level,
}

impl Subject {
    pub fn group(self) -> GroupId {
        self.group
    }

    pub fn level(self) -> Level {
        self.level
    }
}

/// An app that may stand in a sentence.
#[derive(Clone, Debug)]
pub(super) struct App {
    pub(super) subject: Subject,
    key: AppKey,
    title: Title,
    closable: bool,
}

impl App {
    pub(super) fn leading(now: &Now<'_>, leader: &Leader) -> Option<Self> {
        Self::find(now, leader.group, leader.level)
    }

    /// For what can be true of this app alone, however much the others do: the memory of one of its
    /// own processes, its windows, and what it does while the user works with it.
    pub(super) fn itself(now: &Now<'_>, group: GroupId) -> Option<Self> {
        Self::find(now, group, Level::Named)
    }

    fn find(now: &Now<'_>, group: GroupId, level: Level) -> Option<Self> {
        let app = now.frame.apps.get()?.group(group)?;
        // Nobody knows yet which app it really is.
        (!app.provisional).then(|| Self {
            subject: Subject { group, level },
            key: app.key.clone(),
            title: app.title.clone(),
            closable: app.closable == Sig::Value(true),
        })
    }

    pub(super) fn arg(&self) -> Arg {
        Arg::App {
            group: self.subject.group,
            key: self.key.clone(),
            title: self.title.clone(),
        }
    }

    /// The button may offer to ask it to close. An app that only "appears to be" the one never is.
    pub(super) fn can_close(&self) -> bool {
        self.closable && self.subject.level == Level::Named
    }
}

/// An app that used clearly more than the others in one reading.
#[derive(Clone, Copy, Debug)]
pub(super) struct Leader {
    pub(super) group: GroupId,
    pub(super) level: Level,
    /// What it used.
    pub(super) amount: f64,
}

/// When something was read for each process.
#[derive(Clone, Copy, Debug)]
pub(super) struct Turn {
    pub(super) at: Mono,
    /// The turn before it, or the start.
    pub(super) from: Mono,
    pub(super) period: Duration,
}

impl Turn {
    /// A turn that came later than usual counts only as much as one period: nobody knows what
    /// happened in the time before.
    pub(super) fn counts_from(&self) -> Mono {
        if fresh_enough(self.at.since(self.from), self.period) {
            self.from
        } else {
            Mono(self.at.0.saturating_sub(self.period.as_millis() as u64))
        }
    }
}

/// Who led in each reading of one thing.
#[derive(Clone, Debug, Default)]
pub(super) struct Lead {
    track: Track<Option<GroupId>>,
    /// The newest reading in which each of them led.
    led: Vec<(Turn, Leader)>,
    last: Option<Turn>,
    always: Always,
}

/// Whether the same app led in every reading since the start.
#[derive(Clone, Copy, Debug, Default)]
enum Always {
    #[default]
    NothingYet,
    Same {
        group: GroupId,
        from: Mono,
        count: u32,
    },
    No,
}

impl Lead {
    /// Longer than the window of any rule.
    const KEEP_MS: u64 = 60_000;

    pub(super) fn add(&mut self, turn: Turn, leader: Option<Leader>) {
        if turn.at <= turn.from {
            // The very first reading has no speeds, so it says nothing about who leads.
            return;
        }
        let from = turn.counts_from();
        let group = leader.map(|leader| leader.group);
        self.track.push(from, turn.at, group, Self::KEEP_MS);
        self.always = match (self.always, group) {
            (Always::NothingYet, Some(group)) => Always::Same {
                group,
                from,
                count: 1,
            },
            (
                Always::Same {
                    group: before,
                    from,
                    count,
                },
                Some(group),
            ) if before == group => Always::Same {
                group,
                from,
                count: count + 1,
            },
            _ => Always::No,
        };
        let is_old = |at: Mono| turn.at.0.saturating_sub(at.0) > Self::KEEP_MS;
        self.led
            .retain(|(led, leader)| Some(leader.group) != group && !is_old(led.at));
        self.led.extend(leader.map(|leader| (turn, leader)));
        self.last = Some(turn);
    }

    /// The same for something that is read in a rhythm of its own. Returns the turn if it is new.
    pub(super) fn turn(&self, clock: Clock, cadence: Cadence) -> Option<Turn> {
        let before = self.last.map(|turn| turn.at);
        (before != Some(cadence.at)).then(|| Turn {
            at: cadence.at,
            from: before.unwrap_or(clock.start),
            period: Duration::from_millis(cadence.period_ms.into()),
        })
    }

    /// The app to name in a result that began with this hold, and what it used.
    pub(super) fn who(&self, now: &Now<'_>, hold: &Hold, early: bool) -> Option<(App, Leader)> {
        let names = &now.limits.names;
        let leader = if early {
            self.early_name(now.clock, names)
        } else {
            // While Windows saves power there are few readings, and soon after the start they do
            // not fill the window yet. A name that led in all of them does not go away for that.
            self.name(now.clock, hold.enter_window(), names)
                .or_else(|| self.early_name(now.clock, names))
        }?;
        Some((App::leading(now, &leader)?, leader))
    }

    /// It led for most of the window, and until now.
    fn name(&self, clock: Clock, window: u64, names: &Names) -> Option<Leader> {
        let last = self.last?;
        let enough = part(names.window_part, window);
        let led = |leader: &Leader| self.track.time(Some(leader.group), last.at, window) >= enough;
        self.checked(clock, names, led)
    }

    /// It led in every reading since the start.
    fn early_name(&self, clock: Clock, names: &Names) -> Option<Leader> {
        let Always::Same { group, from, count } = self.always else {
            return None;
        };
        let enough = count >= 2 && clock.since(from) >= Condition::FIRST_EARLY;
        self.checked(clock, names, |leader| enough && leader.group == group)
    }

    fn checked(
        &self,
        clock: Clock,
        names: &Names,
        fits: impl Fn(&Leader) -> bool,
    ) -> Option<Leader> {
        let last = self.last?;
        let (turn, leader) = self.led.iter().find(|(_, leader)| fits(leader))?;
        let others = Duration::from_secs(names.other_s.into()).max(last.period * 3 / 2);
        let still = last.at.since(turn.at) < others;
        (still && fresh_enough(clock.now.since(turn.at), turn.period)).then_some(*leader)
    }
}
