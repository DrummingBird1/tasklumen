//! Decides between "checking", "running normally", a finding and "not sure".

use super::{
    Basis, Unsure, VerdictState,
    calm::{Calm, Side},
    condition::part,
    math::seconds,
    thresholds::States as Limits,
    track::Clock,
};
use crate::model::Mono;

/// The state of every frame since the measuring began.
#[derive(Clone, Debug)]
pub(super) struct States {
    state: VerdictState,
    /// The finding of the last frame had not been true for long enough to be sure.
    early: bool,
    /// There was a frame before.
    began: bool,
    /// Something certain has been said. From then on there is always an answer.
    warm: bool,
    /// Since when nothing supports the state any more.
    gone: Option<Mono>,
    /// For how many milliseconds the PC has been measured while nobody knows why it is busy.
    busy: u64,
    /// It is certain that the first seconds are not enough to call the PC calm.
    takes_longer: bool,
}

/// What speaks for a state in this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Signs<'a> {
    /// The headline, and whether it is an early one.
    pub(super) finding: Option<bool>,
    pub(super) calm: &'a Calm,
    /// The user said a short time ago that the PC feels slow.
    pub(super) feels_slow: bool,
}

impl States {
    pub(super) fn new() -> Self {
        Self {
            state: VerdictState::Checking,
            early: false,
            began: false,
            warm: false,
            gone: None,
            busy: 0,
            takes_longer: false,
        }
    }

    pub(super) fn decide(&mut self, clock: Clock, limits: &Limits, signs: &Signs<'_>) {
        let before = self.state;
        if !std::mem::replace(&mut self.began, true) {
            // One frame has no speeds yet, because they need two.
            return;
        }
        let supported = self.supported(clock, limits, signs);
        if supported.is_some() {
            self.gone = None;
        }
        self.state = supported.unwrap_or_else(|| self.unsupported(clock, limits, signs.calm));
        self.early = signs.finding.unwrap_or(self.early && self.state == before);
        self.warm |= match self.state {
            VerdictState::Checking => false,
            VerdictState::Finding => !self.early,
            VerdictState::Calm | VerdictState::NotSure(_) => true,
        };
        self.measure(clock, limits, signs.calm, before);
    }

    /// The first state that something speaks for.
    fn supported(&self, clock: Clock, limits: &Limits, signs: &Signs<'_>) -> Option<VerdictState> {
        let calm = signs.calm;
        let age = clock.age();
        let was = |side, window, share| calm.time(side, clock, window) >= part(share, window);
        let (calm_time, busy_time) = (seconds(limits.calm_s), seconds(limits.busy_s));
        if signs.finding.is_some() {
            Some(VerdictState::Finding)
        } else if calm.is_blind(clock, seconds(limits.blind_s)) {
            Some(VerdictState::NotSure(Unsure::Blind))
        } else if age >= calm_time
            && calm.side() == Side::Inside
            && was(Side::Inside, calm_time, limits.calm_part)
        {
            Some(if signs.feels_slow {
                VerdictState::NotSure(Unsure::Normal)
            } else {
                VerdictState::Calm
            })
        } else if age >= busy_time && was(Side::Outside, busy_time, limits.busy_part) {
            Some(VerdictState::NotSure(Unsure::Busy))
        } else if age < busy_time && !self.warm {
            Some(VerdictState::Checking)
        } else {
            None
        }
    }

    /// The state stays, so that a short moment changes nothing. What was measured stays only for
    /// a while.
    fn unsupported(&mut self, clock: Clock, limits: &Limits, calm: &Calm) -> VerdictState {
        let stays = match self.state {
            VerdictState::Calm | VerdictState::NotSure(Unsure::Busy) => true,
            VerdictState::Checking => false,
            VerdictState::Finding if self.early => false,
            VerdictState::Finding | VerdictState::NotSure(Unsure::Blind | Unsure::Normal) => {
                let gone = *self.gone.get_or_insert(clock.now);
                clock.since(gone) < seconds(limits.stay_s)
            }
        };
        if stays {
            return self.state;
        }
        self.gone = None;
        VerdictState::NotSure(if calm.is_missing_now() {
            Unsure::Blind
        } else {
            Unsure::Busy
        })
    }

    fn measure(&mut self, clock: Clock, limits: &Limits, calm: &Calm, before: VerdictState) {
        let age = clock.age();
        if self.state == VerdictState::Checking {
            let lost = calm.time(Side::Outside, clock, age) + calm.time(Side::Unknown, clock, age);
            let calm_time = seconds(limits.calm_s);
            let spare = calm_time - part(limits.calm_part, calm_time);
            self.takes_longer |= lost > spare || age >= calm_time;
        }
        let busy = VerdictState::NotSure(Unsure::Busy);
        if self.state != busy {
            return;
        }
        if before != busy {
            let window = seconds(limits.busy_s).min(age);
            let since = calm.outside_since(clock, window);
            let since = since.unwrap_or(Mono(clock.now.0 - window));
            self.busy = calm.measured(clock, since);
        } else if calm.side() != Side::Unknown {
            self.busy += clock.step();
        }
    }

    pub(super) fn state(&self) -> VerdictState {
        self.state
    }

    /// `None`: a finding has its own, and the others need none.
    pub(super) fn basis(&self, clock: Clock, limits: &Limits) -> Option<Basis> {
        let whole = |ms: u64| (ms / 1000).try_into().unwrap_or(u32::MAX);
        match self.state {
            VerdictState::Checking => Some(Basis::Measured {
                s: whole(clock.age()),
                of: Some(u32::from(if self.takes_longer {
                    limits.busy_s
                } else {
                    limits.calm_s
                })),
            }),
            VerdictState::NotSure(Unsure::Busy) => Some(Basis::Measured {
                s: whole(self.busy),
                of: None,
            }),
            _ => None,
        }
    }
}
