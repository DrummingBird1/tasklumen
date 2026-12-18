use super::*;
use crate::win::TestClock;
use std::time::Instant;
use tasklumen_core::model::{
    Arch, IoTotals, ProcClass, Refused, Sig, Ticks, Why,
    raw::{RawProc, Reading},
};

/// For the tests of other files too.
pub(crate) fn shared() -> Arc<Shared> {
    with_clock(Clock::Windows)
}

/// The same with a clock that stands still until the test moves it.
pub(crate) fn shared_and_clock() -> (Arc<Shared>, Arc<TestClock>) {
    let clock = Arc::new(TestClock::default());
    clock.pass(1_000_000);
    (with_clock(Clock::Test(clock.clone())), clock)
}

fn with_clock(clock: Clock) -> Arc<Shared> {
    let statics = Statics::at_start(26200, 0, Arch::X64, 4);
    Arc::new(Shared::new(clock, statics, Speed::Normal).unwrap())
}

/// Other threads need a moment.
pub(crate) fn wait_for(what: &str, mut there: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !there() {
        assert!(begin.elapsed() < Duration::from_secs(60), "no {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

fn rings(shared: &Shared, role: Role) -> bool {
    shared.bell(role).wait(Some(Duration::ZERO))
}

#[test]
fn a_change_wakes_the_thread_that_reads_it_once() {
    let (shared, clock) = shared_and_clock();
    shared.report(Change::Volumes);
    shared.report(Change::Sessions);
    assert!(rings(&shared, Role::Device) && rings(&shared, Role::Worker));
    assert!(!rings(&shared, Role::Sampler) && !rings(&shared, Role::Watch));
    shared.report(Change::Volumes);
    assert!(!rings(&shared, Role::Device));
    // It knows now when it has to look, and takes the report then.
    let ripe = shared.next_change(Role::Device).unwrap();
    assert_eq!(shared.changes(Role::Device), Changes::default());
    clock.pass(ripe.since(shared.clock.now()).as_millis() as u64);
    assert!(shared.changes(Role::Device).contains(Change::Volumes));
    assert_eq!(shared.next_change(Role::Device), None);
}

#[test]
fn the_same_orders_again_wake_nobody() {
    let shared = shared();
    let mut orders = Orders::clone(&shared.orders());
    shared.give(orders.clone());
    assert!(!rings(&shared, Role::Device));
    orders.pages.push(Page::Services);
    shared.give(orders.clone());
    assert!(rings(&shared, Role::Device) && rings(&shared, Role::Watch));
    assert_eq!(*shared.orders(), orders);
}

#[test]
fn an_answer_wakes_only_who_asked() {
    let shared = shared();
    let window = shared.subscribe(Consumer::Window);
    let cli = shared.subscribe(Consumer::Cli);
    let id = shared.ask(Consumer::Cli, Query::StartupItems);
    let other = shared.ask(Consumer::Window, Query::StartupItems);
    assert!(rings(&shared, Role::Worker));
    shared.cancel(other);

    let question = shared.next_question().unwrap();
    assert_eq!((question.id, question.consumer), (id, Consumer::Cli));
    assert!(shared.next_question().is_none());
    let answer = Answer {
        done: true,
        result: Err(Refused::NotFound),
    };
    shared.answer(other, answer.clone());
    shared.answer(id, answer.clone());
    assert!(window.try_recv().is_err());
    assert!(cli.try_recv().is_ok());
    assert!(shared.still_wanted(id));
    assert_eq!(shared.take_answer(id), Some(answer));
    assert!(!shared.still_wanted(id));
}

/// Somebody who types on asks again and again.
#[test]
fn only_the_newest_question_is_answered() {
    let shared = shared();
    let ask = || shared.ask(Consumer::Window, Query::StartupItems);
    let window = shared.subscribe(Consumer::Window);
    let first = ask();
    assert_eq!(shared.next_question().unwrap().id, first);
    shared.cancel(first);
    let second = ask();
    shared.cancel(second);
    let third = ask();

    // The worker still looks for the first answer. It can see that nobody wants it.
    assert!(!shared.still_wanted(first) && shared.still_wanted(third));
    let answer = Answer {
        done: true,
        result: Err(Refused::NotFound),
    };
    shared.answer(first, answer.clone());
    assert!(window.try_recv().is_err() && shared.take_answer(first).is_none());
    assert_eq!(shared.next_question().unwrap().id, third);
    shared.answer(third, answer.clone());
    assert!(window.try_recv().is_ok());
    assert_eq!(shared.take_answer(third), Some(answer));
    assert!(shared.next_question().is_none());
}

/// Three threads that wait for news, as the window, the small window and the command line do. One
/// of them is asleep half of the time.
#[test]
fn everybody_ends_at_the_last_snapshot_with_all_answers() {
    const LAST: u64 = 1000;
    let shared = shared();
    let consumers = [Consumer::Window, Consumer::Flyout, Consumer::Cli];
    let ids: Vec<RequestId> = (0..100)
        .map(|number| shared.ask(consumers[number % 3], Query::StartupItems))
        .collect();
    let readers: Vec<_> = consumers
        .iter()
        .enumerate()
        .map(|(place, consumer)| {
            let bell = shared.subscribe(*consumer);
            let shared = shared.clone();
            let mut open: Vec<_> = ids.iter().copied().skip(place).step_by(3).collect();
            thread::spawn(move || {
                let mut seen = 0;
                for wake_up in 0_u32.. {
                    bell.recv_blocking().unwrap();
                    if place == 1 && wake_up.is_multiple_of(2) {
                        thread::sleep(Duration::from_millis(1));
                    }
                    open.retain(|id| shared.take_answer(*id).is_none());
                    let latest = shared.latest().map_or(0, |snapshot| snapshot.seq);
                    assert!(latest >= seen);
                    seen = latest;
                    if open.is_empty() && seen == LAST {
                        return;
                    }
                }
            })
        })
        .collect();
    for seq in 1..=LAST {
        let snapshot = Snapshot::empty(seq, Mono(seq), 0, Why::NotSampledYet);
        shared.publish(Arc::new(snapshot));
        if seq.is_multiple_of(10) {
            let answer = Answer {
                done: true,
                result: Err(Refused::NotFound),
            };
            shared.answer(ids[(seq / 10 - 1) as usize], answer);
        }
    }
    wait_for("end of the readers", || {
        readers.iter().all(|r| r.is_finished())
    });
    for reader in readers {
        reader.join().unwrap();
    }
}

#[test]
fn a_question_that_was_dropped_gets_an_answer_too() {
    let shared = shared();
    let ids = [Page::Ports, Page::Startup].map(|_| {
        let query = Query::PortOwners {
            port: None,
            proto: None,
        };
        shared.ask(Consumer::Cli, query)
    });
    shared.next_question();
    let partly = Answer {
        done: false,
        result: Err(Refused::NotFound),
    };
    shared.answer(ids[0], partly.clone());
    assert_eq!(shared.take_answer(ids[0]), Some(partly));
    shared.next_question();
    let last = shared.take_answer(ids[0]).unwrap();
    assert!(last.done && matches!(last.result, Err(Refused::Failed(_))));
    assert_eq!(shared.take_answer(ids[1]), None);
}

#[test]
fn if_nobody_can_answer_everybody_hears_it_at_once() {
    let shared = shared();
    let ask = || shared.ask(Consumer::Window, Query::StartupItems);
    let refused = |id| {
        let answer = shared.take_answer(id);
        answer.is_some_and(|a| a.done && matches!(a.result, Err(Refused::Failed(_))))
    };
    let begun = ask();
    shared.next_question();
    let waits = ask();
    assert!(shared.somebody_waits());
    shared.set_nobody_answers(true);
    assert!(refused(begun) && refused(waits) && refused(ask()));
    assert!(!shared.somebody_waits());

    shared.set_nobody_answers(false);
    let later = ask();
    assert_eq!(shared.next_question().unwrap().id, later);
}

#[test]
fn the_worker_hurries_only_while_somebody_waits() {
    let shared = shared();
    assert_eq!(shared.effort(Role::Worker), Effort::Low);
    shared.set_situation(Situation::Calm);
    assert_eq!(shared.effort(Role::Sampler), Effort::Eco);
    shared.ask(Consumer::Window, Query::StartupItems);
    assert!(shared.next_question().is_some());
    assert_eq!(shared.effort(Role::Worker), Effort::Full);
    assert!(shared.next_question().is_none());
    assert_eq!(shared.effort(Role::Worker), Effort::Eco);
    shared.set_situation(Situation::Pending);
    assert_eq!(shared.effort(Role::Sampler), Effort::Full);
    assert_eq!(shared.effort(Role::Worker), Effort::Eco);
}

#[test]
fn who_ended_is_forgotten() {
    let shared = shared();
    let id = |pid| ProcId { pid, start: 1 };
    let unknown = Sig::Unavailable(Why::AccessDenied);
    let identity = Arc::new(Identity {
        path: None,
        package: Sig::Value(None),
        app_id: Sig::Value(None),
        same_user: unknown,
        elevated: unknown,
        critical: unknown,
        core: false,
        company: None,
        description: None,
    });
    shared.keep_identity(id(10), identity.clone());
    shared.keep_identity(id(20), identity.clone());
    assert_eq!(shared.take().identities.len(), 2);
    let sweep = |pids: &[u32]| {
        shared.set_sweep(Arc::new(RawProcs {
            rows: pids.iter().map(|pid| process(id(*pid))).collect(),
            ..RawProcs::default()
        }));
        shared.changes(Role::Worker).contains(Change::Processes)
    };
    assert!(!sweep(&[20]));
    assert_eq!(shared.identity(id(10)), None);
    assert_eq!(shared.identity(id(20)), Some(identity));
    // The worker hears of it until it knows the new one.
    assert!(sweep(&[20, 30]) && sweep(&[20, 30]));
}

#[test]
fn what_comes_in_is_taken_once() {
    let shared = shared();
    let online = |at, data| RawTick {
        online: Some(Reading { at: Mono(at), data }),
        ..RawTick::default()
    };
    shared.put(online(1, Ok(false)));
    shared.put(online(2, Ok(true)));
    assert_eq!(shared.take(), online(2, Ok(true)));
    assert_eq!(shared.take(), RawTick::default());
}

/// A process that does nothing.
pub(crate) fn process(id: ProcId) -> RawProc {
    RawProc {
        id,
        parent_pid: 0,
        name: "a.exe".into(),
        class: ProcClass::Program,
        session: 1,
        base_priority: 8,
        threads: 1,
        handles: 1,
        cycles: 0,
        user: Ticks(0),
        kernel: Ticks(0),
        busiest_thread: None,
        suspended: false,
        ws: 0,
        ws_private: 0,
        ws_peak: 0,
        commit: 0,
        paged_pool: 0,
        nonpaged_pool: 0,
        faults: 0,
        hard_faults: 0,
        io: IoTotals::default(),
        disk: Sig::Unavailable(Why::NotSupported),
        job: Sig::Unavailable(Why::NotSupported),
    }
}
