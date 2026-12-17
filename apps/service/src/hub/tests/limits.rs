//! Nobody can use the service up, and it does not run for nobody.

use super::*;
use crate::fake::ADMINISTRATOR;
use crate::hub::Tick;
use crate::hub::counters::Wanted;
use crate::probe::Reading;
use tasklumen_ipc::ids::{Mono, PlanId};
use tasklumen_ipc::msg::{ExtraProc, SessionOp, TargetId};

const SECOND: Duration = Duration::from_secs(1);

const DISCONNECT: Action = Action::Session {
    id: 1,
    op: SessionOp::Disconnect,
};

#[test]
fn somebody_who_says_nothing_has_to_go() {
    let bench = Bench::new();
    let mut first = bench.arrive(1).unwrap();
    bench.wait(Duration::from_millis(500));
    let mut second = bench.arrive(1).unwrap();
    // Another session does not take their place, and neither does one that has said hello.
    let mut elsewhere = bench.arrive(2).unwrap();
    let mut app = bench.connect(APP);
    assert!(first.is_closed());
    assert!(!second.is_closed());
    bench.later(Duration::from_millis(1499));
    assert!(!second.is_closed());
    bench.later(Duration::from_millis(501));
    assert!(second.is_closed());
    assert!(elsewhere.is_closed());
    assert!(!app.is_closed());
    // Nothing was said to them, and what they say now is not heard.
    assert_eq!(second.say(APP, &hello(Role::Ui)), None);
    assert_eq!(second.events, []);
}

#[test]
fn a_session_opens_the_pipe_at_most_twenty_times_a_second() {
    let bench = Bench::new();
    let count = |session| {
        let connections = (0..30).filter_map(|_| bench.arrive(session));
        connections.map(|one| one.leave()).count()
    };
    assert_eq!(count(1), 20);
    assert_eq!(count(2), 20);
    assert_eq!(count(1), 0);
    bench.wait(SECOND);
    assert_eq!(count(1), 20);
}

#[test]
fn there_is_an_end_for_everybody_who_waits() {
    let bench = Bench::new();
    let sessions = 10..40;
    let all: Vec<_> = sessions
        .flat_map(|session| [session, session])
        .map(|session| bench.arrive(session))
        .collect();
    assert!(all.iter().all(Option::is_some));
    assert!(bench.arrive(1).is_none());
    all[0].as_ref().unwrap().leave();
    assert!(bench.arrive(1).is_some());
}

#[test]
fn a_user_has_four_connections_and_one_to_approve() {
    let bench = Bench::new();
    let mut apps: Vec<_> = (0..4).map(|_| bench.connect(APP)).collect();
    let (mut fifth, reply) = bench.try_connect(APP);
    assert_eq!(reply, refused(Error::Busy));
    assert!(fifth.is_closed());
    fifth.leave();
    // Only Windows can make somebody an approver.
    let (pretender, reply) = bench.try_connect(Who {
        is_administrator: false,
        ..APPROVER
    });
    assert_eq!(reply, refused(Error::Busy));
    pretender.leave();
    bench.approve(&mut apps[0]);
    bench.connect(Who {
        user: ADMINISTRATOR,
        session: 2,
        ..APP
    });
    apps[1].leave();
    bench.connect(APP);
}

#[test]
fn somebody_who_asks_without_a_pause_gets_one() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    for _ in 0..50 {
        assert_eq!(app.grant(), GrantState::None);
    }
    let step = app.send(&Request::GrantStatus);
    assert!(matches!(step, Step::Rest(time) if time == Duration::from_millis(20)));
    assert_eq!(app.answer(), Some(refused(Error::Busy)));
    bench.wait(SECOND);
    assert_eq!(app.grant(), GrantState::None);
}

#[test]
fn whoever_breaks_the_rules_is_not_told_why() {
    let bench = Bench::new();
    let mut without_hello = bench.arrive(1).unwrap();
    assert_eq!(without_hello.say(APP, &Request::GrantStatus), None);
    assert!(without_hello.is_closed());

    let mut twice = bench.connect(APP);
    twice.send(&hello(Role::Ui));
    assert_eq!(twice.answer(), None);
    assert!(twice.is_closed());
    // What else it has sent is not read any more.
    twice.send(&Request::GrantStatus);
    assert_eq!(twice.answer(), None);

    // One entry says it, and the next one how often it happened.
    assert_eq!(bench.os.logged(), ["Protocol"]);
    bench.later(SECOND);
    assert_eq!(bench.os.logged(), ["Protocol"]);
}

#[test]
fn another_version_of_the_protocol_is_told_which_one_we_speak() {
    let bench = Bench::new();
    let mut conn = bench.arrive(1).unwrap();
    let Request::Hello(mut hello) = hello(Role::Ui) else {
        panic!("no hello");
    };
    hello.proto = PROTO + 1;
    let reply = conn.say(APP, &Request::Hello(hello));
    let need = PROTO;
    assert_eq!(reply, Some(refused(Error::VersionMismatch { need })));
    assert!(conn.is_closed());
}

#[test]
fn one_thing_after_the_other() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let action = DISCONNECT;
    let prepare = Request::Prepare { action };
    let Step::Work(job) = app.send(&prepare) else {
        panic!("nothing to do");
    };
    assert_eq!(app.ask(prepare.clone()), refused(Error::Busy));
    assert_eq!(app.grant(), GrantState::Active);
    let (id, seq) = job.answers();
    bench.hub.run(*job);
    app.read();
    assert!(matches!(app.replies.pop(), Some((answered, Reply::Plan(_))) if answered == seq));

    // There was no thread for it.
    let Step::Work(job) = app.send(&prepare) else {
        panic!("nothing to do");
    };
    let (_, seq) = job.answers();
    drop(job);
    bench.hub.give_up(id, seq);
    assert_eq!(app.answer(), Some(refused(Error::Busy)));
    assert!(matches!(app.ask(prepare), Reply::Plan(_)));
}

#[test]
fn an_administrator_waits_for_his_own_work() {
    let bench = Bench::new();
    let mut app = bench.connect(Who {
        is_administrator: true,
        ..APP
    });
    let active = Reply::Grant(GrantState::Active);
    assert_eq!(app.ask(Request::RequestGrant), active);
    let action = DISCONNECT;
    let Step::Work(job) = app.send(&Request::Prepare { action }) else {
        panic!("nothing to do");
    };
    // Without the approval the work still goes on, and the next approval is work too.
    assert_eq!(app.ask(Request::DropGrant), Reply::Ok);
    assert_eq!(app.ask(Request::RequestGrant), refused(Error::Busy));
    bench.hub.run(*job);
    app.read();
    let reply = app.replies.pop().map(|(_, reply)| reply);
    assert_eq!(reply, Some(refused(Error::NeedGrant)));
    assert_eq!(app.ask(Request::RequestGrant), active);
}

#[test]
fn an_approval_that_could_not_begin_does_not_block_the_next_one() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let mut approver = bench.connect(APPROVER);
    let Step::Work(job) = approver.send(&Request::Approve { request }) else {
        panic!("nothing to do");
    };
    let (id, seq) = job.answers();
    drop(job);
    bench.hub.give_up(id, seq);
    assert_eq!(approver.answer(), Some(refused(Error::Busy)));
    bench.later(Duration::from_secs(120));
    assert_eq!(app.grant(), GrantState::None);
    app.events();
    bench.approve(&mut app);
}

#[test]
fn the_second_commit_within_a_second_has_to_wait() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let mut plans = Vec::new();
    for _ in 0..2 {
        let plan = app.prepare(DISCONNECT);
        assert_eq!(plan.targets[0].what, TargetId::Session(1));
        plans.push(plan);
    }
    let done = Ok(vec![Outcome::Done]);
    assert_eq!(app.commit(&plans[0]), done);
    assert_eq!(app.commit(&plans[1]), Err(Error::Busy));
    bench.wait(Duration::from_millis(999));
    assert_eq!(app.commit(&plans[1]), Err(Error::Busy));
    // The plan was not lost.
    bench.wait(Duration::from_millis(1));
    assert_eq!(app.commit(&plans[1]), done);
    // But each one is good for one time.
    bench.wait(Duration::from_secs(1));
    assert_eq!(app.commit(&plans[1]), Err(Error::Expired));
    bench.wait(Duration::from_secs(1));
    let unknown = Request::Commit { plan: PlanId(9) };
    assert_eq!(app.ask(unknown), refused(Error::NoSuchRequest));
}

#[test]
fn plans_are_few_and_do_not_last() {
    let bench = Bench::new();
    let process = running(8, 80, 4);
    let root = process.id;
    bench.os.pc().processes = vec![process.clone()];
    let mut app = bench.connect_approved();
    let end = Action::EndProcess { proc: root };
    let mut plans = Vec::new();
    for _ in 0..8 {
        let plan = app.prepare(end.clone());
        assert_eq!(plan.expires_s, 60);
        plans.push(plan);
    }
    let action = end.clone();
    assert_eq!(app.ask(Request::Prepare { action }), refused(Error::Busy));
    assert_eq!(bench.os.open(), 9);
    let cancel = |plan: &Plan| Request::Cancel { plan: plan.id };
    assert_eq!(app.ask(cancel(&plans[0])), Reply::Ok);
    assert_eq!(bench.os.open(), 8);

    // Too late, whether or not somebody has cleaned up.
    bench.wait(Duration::from_secs(60));
    assert_eq!(app.ask(cancel(&plans[1])), refused(Error::Expired));
    bench.hub.tick();
    assert_eq!(bench.os.open(), 1);
    assert_eq!(app.commit(&plans[2]), Err(Error::Expired));
    assert_eq!(bench.os.done(), [""; 0]);

    // All plans together hold at most 256 processes.
    let children = (0..199).map(|index| running(1000 + index, 90, 8));
    let family = children.chain([process]);
    bench.os.pc().processes = family.collect();
    let action = Action::EndTree { root };
    app.prepare(action.clone());
    assert_eq!(app.ask(Request::Prepare { action }), refused(Error::Busy));
    assert_eq!(bench.os.open(), 201);
    app.prepare(end);
}

#[test]
fn a_client_that_takes_no_answer_is_given_up() {
    let bench = Bench::new();
    let app = bench.connect(APP);
    // Nobody reads the pipe, so the first answer stays on its way.
    let status = |seq| bench.hub.receive(app.id, seq, &Request::GrantStatus);
    status(10);
    assert!(matches!(app.mailbox.next(), Next::Send(_)));
    status(11);
    bench.later(Duration::from_millis(4999));
    assert!(!app.mailbox.is_aborted());
    bench.later(Duration::from_millis(1));
    assert!(app.mailbox.is_aborted());
}

#[test]
fn the_service_stops_when_nobody_needs_it() {
    let bench = Bench::new();
    let idle = |seconds| Tick {
        stop: seconds == 0,
        again: Duration::from_secs(seconds),
    };
    assert_eq!(bench.hub.tick(), idle(60));
    bench.wait(Duration::from_secs(59));
    assert_eq!(bench.hub.tick(), idle(1));
    let mut app = bench.connect_approved();
    bench.wait(Duration::from_secs(1000));
    assert!(!bench.hub.tick().stop);

    // The connection ends, and its work goes on for a while.
    let action = DISCONNECT;
    let Step::Work(job) = app.send(&Request::Prepare { action }) else {
        panic!("nothing to do");
    };
    app.leave();
    bench.wait(Duration::from_secs(100));
    assert!(!bench.hub.tick().stop);
    assert!(!bench.hub.is_empty());
    bench.hub.run(*job);
    assert!(bench.hub.is_empty());
    assert_eq!(bench.os.open(), 0);
    assert_eq!(bench.hub.tick(), idle(60));
    bench.wait(Duration::from_secs(60));
    assert_eq!(bench.hub.tick(), idle(0));
}

#[test]
fn counters_are_only_read_for_somebody() {
    let bench = Bench::new();
    let wanted = || bench.hub.wanted();
    let nothing = Wanted {
        streams: Streams::empty(),
        is_due: false,
        wait: None,
    };
    assert_eq!(wanted(), nothing);
    let mut app = bench.connect(APP);
    let subscribe = |streams| Request::Subscribe {
        streams,
        interval_ms: 1000,
    };
    let none = subscribe(Streams::empty());
    assert_eq!(app.ask(none), refused(Error::Unsupported));
    assert_eq!(app.ask(subscribe(Streams::all())), Reply::Ok);
    assert!(wanted().is_due);
    assert_eq!(wanted().streams, Streams::all());

    let reading = |at| Reading {
        at: Mono(at),
        processes: vec![ExtraProc {
            id: app.program.id,
            net_rx: Some(at),
            net_tx: None,
            disk_read: None,
            disk_write: None,
        }],
        events: 0,
        lost_events: 0,
    };
    bench.hub.publish(&reading(0));
    assert_eq!(wanted().wait, Some(SECOND));
    assert!(!wanted().is_due);
    bench.wait(SECOND);
    bench.hub.publish(&reading(1000));
    let received: Vec<_> = app
        .events()
        .into_iter()
        .map(|event| match event {
            Event::Sample(sample) => sample.procs[0].net_rx,
            event => panic!("{event:?}"),
        })
        .collect();
    assert_eq!(received, [Some(0), Some(1000)]);

    // The network counters go on for a minute, in case that somebody comes back.
    assert_eq!(app.ask(Request::Unsubscribe), Reply::Ok);
    let rest = Wanted {
        streams: Streams::NET,
        is_due: false,
        wait: Some(Duration::from_secs(60)),
    };
    assert_eq!(wanted(), rest);
    bench.wait(Duration::from_secs(60));
    assert_eq!(wanted(), nothing);
}

#[test]
fn nobody_waits_for_a_connection_that_is_closing() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let subscribe = Request::Subscribe {
        streams: Streams::NET,
        interval_ms: 1000,
    };
    assert_eq!(app.ask(subscribe), Reply::Ok);
    app.send(&hello(Role::Ui));
    assert!(!bench.hub.wanted().is_due);
    app.leave();
    assert_eq!(bench.hub.wanted().wait, Some(Duration::from_secs(60)));
}

#[test]
fn counters_that_do_not_exist_are_not_promised() {
    let os = Arc::new(Fake::default());
    let version = BStr::new("1.2.3").unwrap();
    let hub = Arc::new(Hub::new(os.clone(), version, Streams::DISK));
    let bench = Bench { hub, os };
    let mut app = bench.connect(APP);
    for (streams, reply) in [
        (Streams::DISK, Reply::Ok),
        (Streams::NET, refused(Error::Unsupported)),
        (Streams::all(), refused(Error::Unsupported)),
    ] {
        let interval_ms = 1000;
        let request = Request::Subscribe {
            streams,
            interval_ms,
        };
        assert_eq!(app.ask(request), reply);
    }
    // The one that works goes on.
    assert_eq!(bench.hub.wanted().streams, Streams::DISK);
}
