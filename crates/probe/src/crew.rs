//! Threads that can get stuck, and others that take over their work.
//!
//! A driver can keep a thread for ever. Such a thread is never ended from outside, because it may
//! hold a lock that the whole program needs. Another one of its crew goes on instead, without the
//! device that hangs.

use crate::{
    jobs::Source,
    shared::{Changes, Question, Role, Shared},
    win::{Alarm, silence_error_dialogs},
};
use parking_lot::Mutex;
use std::{
    io, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, mpsc},
    time::Duration,
};
use tasklumen_core::model::{
    Collector, Mono, Why,
    raw::{New, RawTick, Reading},
};

/// All threads of one role. One of them works, one is ready, and some can be stuck.
pub(crate) struct Crew {
    post: Arc<Post>,
    active: Arc<Seat>,
    spare: Option<Spare>,
    /// They were replaced, and their last call has not come back yet.
    stuck: Vec<Arc<Seat>>,
    /// The thread hangs, and nobody can take over.
    helpless: bool,
}

/// What every thread of the crew knows.
struct Post {
    role: Role,
    shared: Arc<Shared>,
    /// A call that takes longer is stuck.
    patience: Duration,
    work: Box<Work>,
}

type Work = dyn Fn(&Shift<'_>) + Send + Sync;

/// A thread that waits for the moment when it is needed.
struct Spare {
    seat: Arc<Seat>,
    start: mpsc::Sender<()>,
}

/// What one thread does now.
#[derive(Default)]
struct Seat(Mutex<Doing>);

#[derive(Default)]
struct Doing {
    /// The thread runs. A new one can be kept from that by a lock of Windows.
    there: bool,
    call: Option<Call>,
    replaced: bool,
}

#[derive(Clone, Copy)]
struct Call {
    source: Source,
    /// On the clock that stands still while the PC sleeps. A call from before the sleep does not
    /// hang.
    since: Duration,
    stuck: bool,
}

impl Crew {
    /// No more threads than this are given up at the same time.
    const MOST_STUCK: usize = 3;
    /// Somebody waits for an answer, and the worker hangs in something that nobody asked for. Then
    /// this is long enough.
    const SOMEBODY_WAITS: Duration = Duration::from_secs(3);
    /// A thread needs far less than this to begin, unless a lock of Windows keeps it from that.
    const TO_BEGIN: Duration = Duration::from_secs(5);

    /// Starts the first thread. `work` is its whole life: it goes on until [`Shift::wait`] says that
    /// it is over. A thread that takes over begins it from the start.
    pub(crate) fn start(
        role: Role,
        shared: &Arc<Shared>,
        patience: Duration,
        work: impl Fn(&Shift<'_>) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let post = Arc::new(Post {
            role,
            shared: shared.clone(),
            patience,
            work: Box::new(work),
        });
        Ok(Self {
            active: post.hire()?.begin(),
            post,
            spare: None,
            stuck: Vec::new(),
            helpless: false,
        })
    }

    /// Has a second thread ready. It must be there before it is needed, because a new thread waits
    /// for a lock of Windows that the stuck call may hold. This takes time, so do it only after the
    /// start is settled.
    pub(crate) fn prepare(&mut self) {
        if self.spare.is_none() {
            match self.post.hire() {
                Ok(spare) => self.spare = Some(spare),
                Err(error) => log::warn!("no second {}: {error}", self.post.role.name()),
            }
        }
    }

    /// Looks whether the thread hangs, and lets another one go on if so. The sampler calls it with
    /// every snapshot.
    pub(crate) fn supervise(&mut self) {
        self.stuck.retain(|seat| seat.0.lock().call.is_some());
        let source = self.stuck_call();
        if let Some(source) = source
            && self.stuck.len() < Self::MOST_STUCK
        {
            self.prepare();
            // The call can have come back just now.
            let ready = self.spare.take_if(|spare| spare.seat.0.lock().there);
            if let Some(spare) = ready {
                if self.active.give_up() {
                    log::warn!("{} hangs in {source:?}", self.post.role.name());
                    self.stuck
                        .push(mem::replace(&mut self.active, spare.begin()));
                    self.prepare();
                } else {
                    self.spare = Some(spare);
                }
            }
        }
        // The same thread still hangs. The next one gets a moment to begin, if there can be one.
        let awake = self.post.shared.clock.awake();
        let late = self.post.patience.saturating_add(Self::TO_BEGIN);
        let helpless = self.active.hangs_since().is_some_and(|since| {
            self.stuck.len() >= Self::MOST_STUCK || awake.saturating_sub(since) > late
        });
        if self.helpless != helpless && self.post.role == Role::Worker {
            self.post.shared.set_nobody_answers(helpless);
        }
        self.helpless = helpless;
    }

    /// What the active thread hangs in. The source is marked, so that nobody else tries it.
    fn stuck_call(&self) -> Option<Source> {
        let shared = &self.post.shared;
        let mut doing = self.active.0.lock();
        let call = doing.call.as_mut()?;
        let time = shared.clock.awake().saturating_sub(call.since);
        let urgent = self.post.role == Role::Worker
            && call.source.collector != Collector::Questions
            && shared.somebody_waits();
        let patience = if urgent {
            self.post.patience.min(Self::SOMEBODY_WAITS)
        } else {
            self.post.patience
        };
        if !call.stuck && time > patience {
            call.stuck = true;
            // While the lock is held, the thread cannot say yet that the call came back.
            shared.jobs.hangs(call.source);
        }
        call.stuck.then_some(call.source)
    }
}

impl Post {
    fn hire(self: &Arc<Self>) -> io::Result<Spare> {
        let seat = Arc::new(Seat::default());
        let (start, wait) = mpsc::channel();
        let (post, own) = (self.clone(), seat.clone());
        self.role.spawn(move || {
            silence_error_dialogs();
            own.0.lock().there = true;
            // It fails when the crew is gone.
            if wait.recv().is_ok() {
                post.serve(&own);
            }
        })?;
        Ok(Spare { seat, start })
    }

    fn serve(&self, seat: &Seat) {
        self.shared.enlist(self.role);
        let shift = Shift {
            post: self,
            seat,
            alarm: match self.role {
                // It uses COM, which sends it messages.
                Role::Worker => Alarm::with_messages(),
                _ => Alarm::new(),
            },
        };
        while catch_unwind(AssertUnwindSafe(|| (self.work)(&shift))).is_err() {
            log::error!("{} has a mistake and begins again", self.role.name());
            let later = self.shared.clock.now().plus(Duration::from_secs(60));
            while self.shared.clock.now() < later {
                if shift.wait(Some(later)).is_none() {
                    return;
                }
            }
        }
    }
}

impl Spare {
    fn begin(self) -> Arc<Seat> {
        // It cannot fail: the thread waits for exactly this.
        let _ = self.start.send(());
        self.seat
    }
}

impl Seat {
    /// From now on another thread does the work. `false`: the call is back, so it is not needed.
    fn give_up(&self) -> bool {
        let mut doing = self.0.lock();
        doing.replaced = doing.call.is_some_and(|call| call.stuck);
        doing.replaced
    }

    fn hangs_since(&self) -> Option<Duration> {
        let call = self.0.lock().call.filter(|call| call.stuck)?;
        Some(call.since)
    }
}

/// What ended the waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Woken {
    Bell,
    Time,
}

/// The time in which a thread is the active one of its crew.
pub(crate) struct Shift<'a> {
    post: &'a Post,
    seat: &'a Seat,
    alarm: Alarm,
}

impl Shift<'_> {
    /// For everything that a thread may still do after another one has replaced it. What it must not
    /// do then is in here.
    pub(crate) fn shared(&self) -> &Arc<Shared> {
        &self.post.shared
    }

    /// Makes a call that can take long. `None`: the shift is over, so nothing is read any more.
    pub(crate) fn run<T>(
        &self,
        source: impl Into<Source>,
        call: impl FnOnce() -> Result<T, Why>,
    ) -> New<T> {
        if self.over() {
            return None;
        }
        let source = source.into();
        let reading = self.shared().jobs.run(source, || {
            // Only now it is certain that the call is made. A thread that just passes a source that
            // hangs must not look as if it did too: at its end, the source would count as free.
            let before = self.seat.0.lock().call.replace(Call {
                source,
                since: self.shared().clock.awake(),
                stuck: false,
            });
            debug_assert!(before.is_none(), "a call inside of a call");
            call()
        });
        let ended = self.seat.0.lock().call.take();
        if !ended.is_some_and(|call| call.stuck) {
            return Some(reading);
        }
        self.shared().jobs.came_back(source);
        // Nobody knows how old the result is.
        (!self.over()).then(|| Reading {
            at: self.shared().clock.now(),
            data: Err(Why::SourceFailed),
        })
    }

    /// Hands something over for the next snapshot. A thread that was replaced has nothing new.
    pub(crate) fn put(&self, tick: RawTick) {
        if !self.over() {
            self.shared().put(tick);
        }
    }

    /// What Windows reported since the last time that the thread asked.
    pub(crate) fn changes(&self) -> Changes {
        if self.over() {
            return Changes::default();
        }
        self.shared().changes(self.post.role)
    }

    /// See [`Shared::next_question`].
    pub(crate) fn next_question(&self) -> Option<Question> {
        (!self.over()).then(|| self.shared().next_question())?
    }

    /// Waits until this time, or until the bell rings. Without a time, only the bell ends it.
    /// `None`: the shift is over, and the thread has to leave.
    pub(crate) fn wait(&self, until: Option<Mono>) -> Option<Woken> {
        if self.over() {
            return None;
        }
        let shared = self.shared();
        let time = until.map(|until| until.since(shared.clock.now()));
        let bell = shared.bell(self.post.role);
        let rang = self.alarm.wait(bell, time, shared.delay());
        (!self.over()).then_some(if rang { Woken::Bell } else { Woken::Time })
    }

    pub(crate) fn role(&self) -> Role {
        self.post.role
    }

    fn over(&self) -> bool {
        self.shared().stopping() || self.seat.0.lock().replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{
        Change,
        tests::{shared, shared_and_clock, wait_for},
    };
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use tasklumen_core::model::{CollectorState, Consumer, Query};

    const PATIENCE: Duration = Duration::from_secs(15);

    fn in_a_call(seat: &Seat) -> bool {
        seat.0.lock().call.is_some()
    }

    /// The thread that takes over needs a moment to begin.
    fn supervise_until(crew: &mut Crew, stuck: usize) {
        wait_for("thread that takes over", || {
            crew.supervise();
            crew.stuck.len() == stuck
        });
    }

    fn next_tick(shared: &Shared) -> RawTick {
        let mut tick = RawTick::default();
        wait_for("reading", || {
            tick = shared.take();
            tick != RawTick::default()
        });
        tick
    }

    #[test]
    fn a_device_that_hangs_stops_only_itself() {
        let (shared, clock) = shared_and_clock();
        let (release, gate) = mpsc::channel();
        let gate = Mutex::new(gate);
        let work = move |shift: &Shift<'_>| {
            loop {
                shift.put(RawTick {
                    metered: shift.run(Source::of(Collector::Disks, 1), || {
                        gate.lock().recv().map_err(|_| Why::SourceFailed)
                    }),
                    online: shift.run(Collector::Network, || Ok(true)),
                    ..RawTick::default()
                });
                if shift.wait(None).is_none() {
                    return;
                }
            }
        };
        let mut crew = Crew::start(Role::Device, &shared, PATIENCE, work).unwrap();
        wait_for("call", || in_a_call(&crew.active));
        clock.pass(15_000);
        // The PC sleeps. That says nothing about the device.
        clock.sleep(3_600_000);
        crew.supervise();
        assert!(crew.stuck.is_empty() && shared.jobs.take().is_empty());

        // The second thread goes on without the device.
        clock.pass(1);
        supervise_until(&mut crew, 1);
        let tick = next_tick(&shared);
        assert_eq!(tick.online.unwrap().data, Ok(true));
        assert_eq!(tick.metered.unwrap().data, Err(Why::SourceFailed));
        assert_eq!(shared.jobs.take()[0].state, CollectorState::Stuck);

        // The call comes back. Its result is dropped, but the device can be read again.
        release.send(false).unwrap();
        wait_for("end of the first thread", || {
            crew.supervise();
            crew.stuck.is_empty()
        });
        wait_for("free device", || {
            let spent = shared.jobs.take();
            spent.iter().all(|s| s.state == CollectorState::Working)
        });
        assert_eq!(shared.take(), RawTick::default());
        release.send(true).unwrap();
        shared.ring(Role::Device);
        assert_eq!(next_tick(&shared).metered.unwrap().data, Ok(true));
        shared.stop();
    }

    #[test]
    fn a_thread_that_was_replaced_takes_nothing_away() {
        let shared = shared();
        shared.ask(Consumer::Cli, Query::StartupItems);
        shared.report(Change::Processes);
        let post = Post {
            role: Role::Worker,
            shared: shared.clone(),
            patience: PATIENCE,
            work: Box::new(|_| {}),
        };
        let seat = Seat::default();
        seat.0.lock().replaced = true;
        let shift = Shift {
            post: &post,
            seat: &seat,
            alarm: Alarm::new(),
        };
        assert!(shift.run(Collector::Cpu, || Ok(())).is_none());
        shift.put(RawTick {
            filetime: 1,
            ..RawTick::default()
        });
        assert!(shift.next_question().is_none());
        assert_eq!(shift.changes(), Changes::default());
        assert_eq!(shift.wait(None), None);

        assert_eq!(shared.take(), RawTick::default());
        assert!(shared.next_question().is_some());
        assert!(shared.changes(Role::Worker).contains(Change::Processes));
    }

    /// A thread can lose the processor for a long time at any place, and the supervisor can look
    /// right then.
    #[test]
    fn who_only_passes_a_source_that_hangs_is_not_stuck() {
        let (shared, clock) = shared_and_clock();
        let wall = Arc::new(Mutex::new(()));
        let closed = wall.lock();
        let passed = Arc::new(AtomicU32::new(0));
        let (door, count) = (wall.clone(), passed.clone());
        let work = move |shift: &Shift<'_>| {
            let wait = || {
                drop(door.lock());
                Ok(())
            };
            while shift.run(Collector::Network, wait).is_some() {
                count.fetch_add(1, Relaxed);
            }
        };
        let mut crew = Crew::start(Role::Device, &shared, PATIENCE, work).unwrap();
        wait_for("call", || in_a_call(&crew.active));
        wait_for("many rounds", || {
            for _ in 0..100 {
                clock.pass(16_000);
                crew.supervise();
            }
            passed.load(Relaxed) > 10_000
        });
        assert_eq!(crew.stuck.len(), 1);
        assert_eq!(shared.jobs.take()[0].state, CollectorState::Stuck);
        shared.stop();
        drop(closed);
    }

    #[test]
    fn who_waits_for_an_answer_does_not_wait_for_a_thread_that_hangs() {
        let (shared, clock) = shared_and_clock();
        let wall = Arc::new(Mutex::new(()));
        let closed = wall.lock();
        let door = wall.clone();
        // It hangs in something of its own first, and then in every question.
        let work = move |shift: &Shift<'_>| {
            let hang = || {
                drop(door.lock());
                Ok(())
            };
            shift.run(Collector::Identity, hang);
            loop {
                while let Some(question) = shift.next_question() {
                    shift.run(Source::of(Collector::Questions, question.id.0), hang);
                }
                if shift.wait(None).is_none() {
                    return;
                }
            }
        };
        let mut crew = Crew::start(Role::Worker, &shared, PATIENCE, work).unwrap();
        crew.prepare();
        wait_for("call", || in_a_call(&crew.active));
        clock.pass(4000);
        crew.supervise();
        assert!(crew.stuck.is_empty());
        let ask = || shared.ask(Consumer::Cli, Query::StartupItems);
        let mut ids = vec![ask()];
        supervise_until(&mut crew, 1);
        for stuck in [2, 3, 3] {
            wait_for("question", || in_a_call(&crew.active));
            // A question itself gets all the time that it needs.
            clock.pass(14_000);
            crew.supervise();
            assert_eq!(crew.stuck.len(), stuck.min(ids.len()));
            clock.pass(2000);
            ids.push(ask());
            supervise_until(&mut crew, stuck);
        }
        // Nobody is left.
        ids.push(ask());
        for id in ids {
            let answer = shared.take_answer(id).unwrap();
            assert!(answer.done && answer.result.is_err());
        }
        drop(closed);
        wait_for("end of the others", || {
            crew.supervise();
            crew.stuck.is_empty() && !crew.helpless
        });
        let id = ask();
        wait_for("question", || !shared.somebody_waits());
        assert!(shared.still_wanted(id));
        shared.stop();
    }

    #[test]
    fn only_a_few_threads_are_given_up() {
        let (shared, clock) = shared_and_clock();
        let wall = Arc::new(Mutex::new(()));
        let closed = wall.lock();
        let door = wall.clone();
        let work = move |shift: &Shift<'_>| {
            for disk in 0.. {
                let reading = shift.run(Source::of(Collector::Disks, disk), || {
                    drop(door.lock());
                    Ok(())
                });
                let at_once = Some(shift.shared().clock.now());
                if reading.is_none() || shift.wait(at_once).is_none() {
                    return;
                }
            }
        };
        let mut crew = Crew::start(Role::Device, &shared, PATIENCE, work).unwrap();
        crew.prepare();
        for stuck in [1, 2, 3, 3] {
            // The disks that are known to hang are passed without a call.
            wait_for("call", || in_a_call(&crew.active));
            clock.pass(16_000);
            supervise_until(&mut crew, stuck);
        }
        assert!(crew.helpless);
        let states: Vec<_> = shared.jobs.take().iter().map(|s| s.state).collect();
        assert_eq!(states, [CollectorState::Stuck; 4]);

        // The last one was not replaced, so it goes on by itself.
        drop(closed);
        wait_for("end of the others", || {
            crew.supervise();
            crew.stuck.is_empty()
        });
        shared.jobs.take();
        wait_for("next call", || !shared.jobs.take().is_empty());
        shared.stop();
    }
}
