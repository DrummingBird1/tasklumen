//! Lets the collectors of one thread read, each when its time has come.

use crate::{
    collect::{Collect, Entry},
    crew::{Shift, Woken},
    jobs::{Jobs, Source},
    sched::{Dues, Rows},
    shared::{Change, Changes, Orders, Shared},
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    time::Duration,
};
use tasklumen_core::model::{
    Mono, Row, Why,
    raw::{New, RawTick, Reading},
};

/// A collector keeps what it has open for so long after the last time that somebody needed it.
const PATIENCE: Duration = Duration::from_secs(30);

/// The thread on which a collector runs.
#[derive(Clone, Copy)]
pub(crate) enum Caller<'a> {
    /// The one that makes the snapshots. Nobody can replace it.
    Sampler(&'a Arc<Shared>),
    Shift(&'a Shift<'a>),
}

impl<'a> Caller<'a> {
    fn shared(self) -> &'a Arc<Shared> {
        match self {
            Self::Sampler(shared) => shared,
            Self::Shift(shift) => shift.shared(),
        }
    }
}

/// One time that a collector may read.
pub(crate) struct Turn<'a> {
    caller: Caller<'a>,
    orders: &'a Orders,
    due: Rows,
    again: Cell<Option<Duration>>,
    /// A call did not work.
    failed: Cell<bool>,
    /// A call had a mistake. It can have left the collector half changed.
    broken: Cell<bool>,
}

impl Turn<'_> {
    /// Whether it is time to read this row. In a turn because of the bell there can be no such row.
    pub(crate) fn due(&self, row: Row) -> bool {
        self.due.contains(row)
    }

    /// Makes a call into Windows, or a few of them that belong together. It counts what they cost,
    /// and it knows what to do if they fail or never come back. It must not be used inside of
    /// itself.
    ///
    /// `None`: there is nothing to read any more in this turn, because another thread has taken over,
    /// or because an earlier call had a mistake.
    pub(crate) fn run<T>(
        &self,
        source: impl Into<Source>,
        call: impl FnOnce() -> Result<T, Why>,
    ) -> New<T> {
        if self.broken.get() {
            return None;
        }
        let guarded = || {
            self.broken.set(true);
            let result = call();
            self.broken.set(false);
            result
        };
        let reading = match self.caller {
            Caller::Sampler(shared) => Some(shared.jobs.run(source, guarded)),
            Caller::Shift(shift) => shift.run(source, guarded),
        };
        if let Some(Reading {
            data: Err(Why::SourceFailed),
            ..
        }) = reading
        {
            self.failed.set(true);
        }
        reading
    }

    /// Hands something over for the next snapshot. With several devices, do it after each of them:
    /// the next one could hang.
    pub(crate) fn put(&self, tick: RawTick) {
        match self.caller {
            Caller::Sampler(shared) => shared.put(tick),
            Caller::Shift(shift) => shift.put(tick),
        }
    }

    /// What is on the screen, and what the app said at the end of the start.
    pub(crate) fn orders(&self) -> &Orders {
        self.orders
    }

    pub(crate) fn shared(&self) -> &Arc<Shared> {
        self.caller.shared()
    }

    /// For what is read only once or when it changes: there will be another turn for it after this
    /// time, because it did not work, or because there is more to read. Others get their turn first.
    pub(crate) fn again(&self, after: Duration) {
        self.again.set(Some(after));
    }

    /// A function that Windows can call when something changed. It does not keep the probe alive.
    pub(crate) fn reporter(&self, change: Change) -> impl Fn() + Send + Sync + use<> {
        let shared = Arc::downgrade(self.shared());
        move || {
            if let Some(shared) = shared.upgrade() {
                shared.report(change);
            }
        }
    }
}

/// The collectors of one thread.
pub(crate) struct Rounds {
    members: Vec<Member>,
    awake_since: Mono,
}

struct Member {
    entry: &'static Entry,
    /// `None`: it has a mistake. Nobody knows in which state that left it.
    collector: Option<Box<dyn Collect>>,
    dues: Dues,
    demand: Needed,
}

/// Whether somebody needs a collector.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Needed {
    Yes,
    NotSince(Mono),
    /// Nobody, and it has nothing open.
    No,
}

impl Rounds {
    pub(crate) fn new(entries: impl IntoIterator<Item = &'static Entry>, shared: &Shared) -> Self {
        let member = |entry: &'static Entry| Member {
            entry,
            collector: (!shared.jobs.is_off(entry.collector)).then(|| (entry.make)()),
            dues: Dues::new(entry.rows),
            demand: Needed::No,
        };
        Self {
            members: entries.into_iter().map(member).collect(),
            awake_since: shared.orders().awake_since,
        }
    }

    /// Gives a turn to everybody who has something to read. `between` runs at least once, and again
    /// after every turn. `false`: it was nobody's turn.
    pub(crate) fn run(
        &mut self,
        caller: Caller<'_>,
        changes: Changes,
        woken: Woken,
        mut between: impl FnMut(),
    ) -> bool {
        between();
        let shared = caller.shared();
        let orders = shared.orders();
        let now = shared.clock.now();
        self.follow(&orders, now);
        let mut somebody = false;
        for member in self.members.iter_mut().filter(|m| m.may_run(&orders)) {
            if changes.contains_any(member.entry.changes) {
                member.dues.look_again(now);
                shared.jobs.try_again(member.entry.collector);
            }
            let due = member.dues.due(now);
            let bell = member.entry.on_bell && woken == Woken::Bell;
            if !due.is_empty() || (bell && member.dues.needed()) {
                member.take_turn(caller, &orders, due);
                somebody = true;
                between();
            } else if matches!(member.demand, Needed::NotSince(since) if now.since(since) >= PATIENCE)
            {
                member.demand = Needed::No;
                member.guarded(shared, |collector| collector.rest());
            }
        }
        somebody
    }

    /// Takes over new periods. [`Self::run`] does it too, but [`Self::next`] does not.
    pub(crate) fn follow(&mut self, orders: &Orders, now: Mono) {
        let slept = self.awake_since != orders.awake_since;
        self.awake_since = orders.awake_since;
        for member in self.members.iter_mut().filter(|m| m.may_run(orders)) {
            member.dues.follow(&orders.table, now);
            if slept {
                member.dues.restart(now);
            }
            member.demand = match (member.dues.needed(), member.demand) {
                (true, _) => Needed::Yes,
                (false, Needed::Yes) => Needed::NotSince(now),
                (false, before) => before,
            };
        }
    }

    /// When somebody has something to do again.
    pub(crate) fn next(&self) -> Option<Mono> {
        self.members.iter().filter_map(Member::next).min()
    }
}

impl Member {
    fn may_run(&self, orders: &Orders) -> bool {
        self.entry.early || orders.settled.is_some()
    }

    fn take_turn(&mut self, caller: Caller<'_>, orders: &Orders, due: Rows) {
        let shared = caller.shared();
        let turn = Turn {
            caller,
            orders,
            due,
            again: Cell::new(None),
            failed: Cell::new(false),
            broken: Cell::new(false),
        };
        let start = shared.clock.now();
        self.guarded(shared, |collector| collector.collect(&turn));
        self.dues.done(due, start);
        if turn.broken.get() && self.collector.is_some() {
            // That call is never made again. The others go on with a collector that is new.
            self.collector = Some((self.entry.make)());
        }
        // Without a period, nobody else would ask again.
        let after = turn.again.get();
        if let Some(after) = after.or(turn.failed.get().then_some(Jobs::REST)) {
            self.dues.retry(due, shared.clock.now().plus(after));
        }
    }

    /// The calls of a collector are guarded one by one. This is for mistakes between them.
    fn guarded(&mut self, shared: &Shared, work: impl FnOnce(&mut dyn Collect)) {
        let Some(collector) = &mut self.collector else {
            return;
        };
        let worked = catch_unwind(AssertUnwindSafe(|| work(collector.as_mut())));
        if worked.is_err() {
            let collector = self.entry.collector;
            log::error!("{collector:?} has a mistake and is not used any more");
            shared.jobs.switch_off(collector);
            self.collector = None;
        }
    }

    fn next(&self) -> Option<Mono> {
        let rest = match self.demand {
            Needed::NotSince(since) => Some(since.plus(PATIENCE)),
            Needed::Yes | Needed::No => None,
        };
        self.dues.next().into_iter().chain(rest).min()
    }
}

/// The whole life of a thread of a [`crate::crew::Crew`]: its collectors read until the shift is
/// over. For `between`, see [`Rounds::run`].
pub(crate) fn serve(shift: &Shift<'_>, entries: &'static [Entry], between: impl Fn()) {
    let shared = shift.shared();
    let own = entries.iter().filter(|entry| entry.role == shift.role());
    let mut rounds = Rounds::new(own, shared);
    let mut woken = Woken::Time;
    loop {
        rounds.run(Caller::Shift(shift), shift.changes(), woken, &between);
        let change = shared.next_change(shift.role());
        let next = rounds.next().into_iter().chain(change).min();
        match shift.wait(next) {
            Some(by) => woken = by,
            None => return,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
