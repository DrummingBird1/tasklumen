//! Makes a snapshot of what was read, and lets the rules say what it means.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};
use tasklumen_core::{
    derive::{Deriver, Facts},
    history::{HistorySink, UserMark},
    model::{Mono, SignalSet, Snapshot, Timetable, Why, raw::RawTick, unix_seconds},
    rules::{Engine, Frame, Thresholds},
};

pub(crate) struct Judge {
    deriver: Deriver,
    engine: Engine,
    /// `None`: it has a mistake.
    history: Option<Box<dyn HistorySink + Send>>,
    /// The number of the last snapshot.
    pub(super) last: u64,
    /// The last snapshot could not be made because of a mistake.
    broken: bool,
}

pub(super) struct Judged {
    pub(super) snapshot: Snapshot,
    /// What a rule waits for that has to decide quickly.
    pub(super) pending: SignalSet,
    /// What the findings take the names of their apps from.
    pub(super) shown: SignalSet,
}

impl Judge {
    pub(crate) fn new(
        facts: Facts,
        thresholds: Thresholds,
        history: Box<dyn HistorySink + Send>,
    ) -> Self {
        Self {
            deriver: Deriver::new(facts),
            engine: Engine::new(thresholds),
            history: Some(history),
            last: 0,
            broken: false,
        }
    }

    /// Nothing that was measured before the sleep is compared with anything after it.
    pub(super) fn slept(&mut self, now: Mono) {
        self.deriver.slept();
        self.engine.resumed(now);
    }

    /// `marks` is what the user did since the last time.
    pub(super) fn judge(
        &mut self,
        now: Mono,
        raw: &RawTick,
        table: &Timetable,
        marks: &[(Mono, UserMark)],
    ) -> Judged {
        self.last = self.last.saturating_add(1);
        let made = catch_unwind(AssertUnwindSafe(|| {
            let mut snapshot = self.deriver.tick(now, raw, table);
            snapshot.seq = self.last;
            for (at, what) in marks {
                if *what == UserMark::StillSlow {
                    self.engine.user_says_slow(*at);
                }
            }
            let verdict = Arc::new(self.engine.tick(&Frame::from(&snapshot)));
            snapshot.verdict = Some(verdict.clone());
            Judged {
                snapshot,
                pending: self.engine.needs(),
                shown: verdict.names_from(),
            }
        }));
        let was_broken = self.broken;
        self.broken = made.is_err();
        let judged = made.unwrap_or_else(|_| {
            if !was_broken {
                log::error!("a snapshot is empty because of a mistake");
            }
            // The rules can begin again at any time. The rest must stay as it is: much of it was
            // read only once. But no rate goes on from a half of a reading.
            self.engine = Engine::new(self.engine.thresholds().clone());
            self.deriver.slept();
            let calendar = unix_seconds(raw.filetime);
            Judged {
                snapshot: Snapshot::empty(self.last, now, calendar, Why::SourceFailed),
                pending: SignalSet::EMPTY,
                shown: SignalSet::EMPTY,
            }
        });
        self.remember(&judged.snapshot, marks);
        judged
    }

    fn remember(&mut self, snapshot: &Snapshot, marks: &[(Mono, UserMark)]) {
        let Some(history) = &mut self.history else {
            return;
        };
        let kept = catch_unwind(AssertUnwindSafe(|| {
            for (at, what) in marks {
                history.user_marked(*at, *what);
            }
            if let Some(verdict) = &snapshot.verdict {
                history.push(&Frame::from(snapshot), verdict);
            }
        }));
        if kept.is_err() {
            log::error!("the history has a mistake and is not used any more");
            self.history = None;
        }
    }
}
