//! Who gets an approval, and when it ends.

use super::*;
use crate::fake::ADMINISTRATOR;
use crate::os::SessionChange;
use tasklumen_ipc::ids::{EntryId, PlanId};
use tasklumen_ipc::msg::SessionOp;

const NOBODY: GrantRequestId = GrantRequestId([0xee; 16]);
const PROC: ProcId = ProcId { pid: 8, start: 80 };

/// The account of an administrator who is not the user of the app.
const OTHER: Who = Who {
    user: ADMINISTRATOR,
    ..APPROVER
};

/// Every kind of request leads to the next one, with whether it needs an approval. Without an
/// "everything else", so whoever adds a request has to decide it here.
fn next_request(request: &Request) -> Option<(Request, bool)> {
    let request = match request {
        Request::Hello(_) => Request::GrantStatus,
        Request::GrantStatus => Request::Subscribe {
            streams: Streams::all(),
            interval_ms: 1000,
        },
        Request::Subscribe { .. } => Request::Unsubscribe,
        Request::Unsubscribe => Request::RequestGrant,
        Request::RequestGrant => Request::DropGrant,
        Request::DropGrant => Request::InspectGrant { request: NOBODY },
        Request::InspectGrant { .. } => Request::Approve { request: NOBODY },
        Request::Approve { .. } => return Some((Request::Details { proc: PROC }, true)),
        Request::Details { .. } => {
            return Some((
                Request::Handles {
                    proc: PROC,
                    after: 0,
                },
                true,
            ));
        }
        Request::Handles { .. } => {
            let action = Action::EndProcess { proc: PROC };
            return Some((Request::Prepare { action }, true));
        }
        Request::Prepare { .. } => return Some((Request::Commit { plan: PlanId(1) }, true)),
        Request::Commit { .. } => return Some((Request::Cancel { plan: PlanId(1) }, true)),
        Request::Cancel { .. } => return None,
    };
    Some((request, false))
}

#[test]
fn what_needs_an_approval_is_refused_without_one() {
    let bench = Bench::new();
    bench
        .os
        .at_every_step(|step| panic!("{step} without an approval"));
    let mut app = bench.connect(APP);
    let mut last = hello(Role::Ui);
    let mut count = 0;
    while let Some((request, needs_approval)) = next_request(&last) {
        let reply = app.ask(request.clone());
        let is_refused = reply == refused(Error::NeedGrant);
        assert_eq!(is_refused, needs_approval, "{request:?}: {reply:?}");
        last = request;
        count += 1;
    }
    assert_eq!(count, 12);
    assert_eq!(bench.os.open(), 0);
}

#[test]
fn nobody_approves_who_may_not() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let approve = Request::Approve { request };

    // It says that it is the approver, and has no administrator rights.
    let mut normal = bench.connect(Who {
        is_administrator: false,
        ..APPROVER
    });
    assert_eq!(normal.ask(approve.clone()), refused(Error::NotElevated));
    let inspect = Request::InspectGrant { request };
    assert_eq!(normal.ask(inspect.clone()), refused(Error::NotElevated));

    let mut elsewhere = bench.connect(Who {
        session: 2,
        ..APPROVER
    });
    assert_eq!(
        elsewhere.ask(approve.clone()),
        refused(Error::NoSuchRequest)
    );
    assert_eq!(elsewhere.ask(inspect), refused(Error::NoSuchRequest));

    let mut approver = bench.connect(APPROVER);
    let wrong = Request::Approve { request: NOBODY };
    assert_eq!(approver.ask(wrong), refused(Error::NoSuchRequest));
    assert_eq!(app.grant(), GrantState::Pending);

    // Nothing of that has used the request up, and it is good for one time.
    assert_eq!(approver.ask(approve.clone()), Reply::Ok);
    assert_eq!(app.grant(), GrantState::Active);
    assert_eq!(app.ask(Request::DropGrant), Reply::Ok);
    let mut second = bench.connect(OTHER);
    assert_eq!(second.ask(approve), refused(Error::NoSuchRequest));
    assert_eq!(app.grant(), GrantState::None);
}

#[test]
fn a_request_waits_for_two_minutes() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let mut approver = bench.connect(APPROVER);
    bench.later(Duration::from_millis(119_999));
    assert_eq!(app.grant(), GrantState::Pending);
    // Nobody has looked around yet, and still it is too late.
    bench.wait(Duration::from_millis(1));
    let approve = Request::Approve { request };
    assert_eq!(approver.ask(approve.clone()), refused(Error::Expired));
    bench.hub.tick();
    assert_eq!(app.events(), [Event::GrantChanged(GrantState::None)]);
    assert_eq!(approver.ask(approve), refused(Error::NoSuchRequest));
}

#[test]
fn a_new_request_replaces_the_old_one() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let old = app.request_grant();
    let new = app.request_grant();
    let mut approver = bench.connect(APPROVER);
    let reply = approver.ask(Request::Approve { request: old });
    assert_eq!(reply, refused(Error::NoSuchRequest));
    let reply = approver.ask(Request::Approve { request: new });
    assert_eq!(reply, Reply::Ok);
    // With an approval there is nothing to ask for.
    let reply = app.ask(Request::RequestGrant);
    assert_eq!(reply, Reply::Grant(GrantState::Active));
}

#[test]
fn an_approval_belongs_to_one_connection() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let action = Action::Session {
        id: 1,
        op: SessionOp::Disconnect,
    };
    let plan = app.prepare(action.clone());

    // The same program once more.
    let mut second = bench.connect(APP);
    second.program = app.program.clone();
    assert_eq!(second.grant(), GrantState::None);
    assert_eq!(second.commit(&plan), Err(Error::NeedGrant));
    let prepare = Request::Prepare { action };
    assert_eq!(second.ask(prepare), refused(Error::NeedGrant));

    // Also with an approval of its own, it does not get the plan of somebody else.
    let mut third = bench.connect_approved();
    assert_eq!(third.commit(&plan), Err(Error::NoSuchRequest));
    assert_eq!(bench.os.done(), [""; 0]);
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
    assert_eq!(bench.os.done(), ["Disconnect 1"]);
}

#[test]
fn an_approval_ends_with_its_connection() {
    let bench = Bench::new();
    let app = bench.connect_approved();
    assert_eq!(bench.os.open(), 1);
    app.leave();
    assert_eq!(bench.os.open(), 0);
    assert_eq!(bench.os.logged(), ["Grant", "GrantEnded"]);
}

#[test]
fn an_approval_pauses_while_the_user_is_away() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let elsewhere = Who { session: 2, ..APP };
    let mut other = bench.connect(elsewhere);
    bench.approve_as(
        &mut other,
        Who {
            session: 2,
            ..APPROVER
        },
    );
    let tell = |change| bench.hub.session_changed(1, change);
    let paused = [Event::GrantChanged(GrantState::PausedLocked)];
    let active = [Event::GrantChanged(GrantState::Active)];
    let details = Request::Details { proc: PROC };

    tell(SessionChange::Locked);
    assert_eq!(app.events(), paused);
    assert_eq!(app.ask(details.clone()), refused(Error::NeedGrant));
    assert_eq!(app.grant(), GrantState::PausedLocked);
    // Both have to be over.
    tell(SessionChange::Disconnected);
    tell(SessionChange::Unlocked);
    assert_eq!(app.events(), []);
    tell(SessionChange::Connected);
    assert_eq!(app.events(), active);
    let gone = tasklumen_ipc::msg::Refusal::Gone;
    assert_eq!(app.ask(details), refused(Error::Refused(gone)));

    tell(SessionChange::SignedOut);
    assert_eq!(app.events(), [Event::GrantChanged(GrantState::None)]);
    tell(SessionChange::Unlocked);
    assert_eq!(app.grant(), GrantState::None);
    assert_eq!(other.events(), []);
    assert_eq!(other.grant(), GrantState::Active);
}

#[test]
fn an_approval_for_a_session_that_nobody_sees_begins_paused() {
    let bench = Bench::new();
    let away = [
        Presence {
            unlocked: Some(false),
            ..Presence::HERE
        },
        Presence {
            connected: Some(false),
            ..Presence::HERE
        },
        // Windows did not answer.
        Presence::default(),
    ];
    for presence in away {
        bench.os.pc().sessions.get_mut(&1).unwrap().0 = presence;
        let mut app = bench.connect(APP);
        let request = app.request_grant();
        let mut approver = bench.connect(APPROVER);
        assert_eq!(approver.ask(Request::Approve { request }), Reply::Ok);
        let paused = Event::GrantChanged(GrantState::PausedLocked);
        assert_eq!(app.events(), [paused]);
        approver.leave();
        app.leave();
        bench.wait(Duration::from_secs(1));
    }
}

#[test]
fn what_happens_while_windows_is_asked_counts() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let mut approver = bench.connect(APPROVER);
    let Step::Work(job) = approver.send(&Request::Approve { request }) else {
        panic!("nothing to do");
    };
    // The rights are being fetched when the user gives up.
    let hub = bench.hub.clone();
    let id = app.id;
    bench.os.at_every_step(move |_| {
        hub.receive(id, 99, &Request::DropGrant);
    });
    bench.hub.run(*job);
    assert_eq!(approver.answer(), Some(refused(Error::NoSuchRequest)));
    app.read();
    assert_eq!(app.events, []);
    assert_eq!(app.replies, [(99, Reply::Ok)]);
    assert_eq!(bench.os.open(), 0);
}

#[test]
fn what_windows_tells_meanwhile_is_newer_than_its_answer() {
    let locked = Presence {
        unlocked: Some(false),
        ..Presence::HERE
    };
    for (answer, change, state) in [
        (
            Presence::HERE,
            SessionChange::Locked,
            GrantState::PausedLocked,
        ),
        (locked, SessionChange::Unlocked, GrantState::Active),
    ] {
        let bench = Bench::new();
        bench.os.pc().sessions.get_mut(&1).unwrap().0 = answer;
        let mut app = bench.connect(APP);
        let request = app.request_grant();
        let mut approver = bench.connect(APPROVER);
        let hub = bench.hub.clone();
        bench.os.at_every_step(move |step| {
            if step == "presence" {
                hub.session_changed(1, change);
            }
        });
        assert_eq!(approver.ask(Request::Approve { request }), Reply::Ok);
        assert_eq!(app.events(), [Event::GrantChanged(state)]);
        assert_eq!(app.grant(), state);
    }
}

#[test]
fn an_approval_that_was_given_back_does_not_begin() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let mut first = bench.connect(APPROVER);
    let mut second = bench.connect(OTHER);
    // While the session is looked at, the user gives up, asks again, and somebody else approves.
    let hub = bench.hub.clone();
    let (app_id, second_id) = (app.id, second.id);
    bench.os.at_every_step(move |step| {
        if step == "presence" {
            hub.receive(app_id, 10, &Request::DropGrant);
            hub.receive(app_id, 11, &Request::RequestGrant);
            let request = GrantRequestId([2; 16]);
            let approve = Request::Approve { request };
            if let Step::Work(job) = hub.receive(second_id, 10, &approve) {
                hub.run(*job);
            }
        }
    });
    let reply = first.ask(Request::Approve { request });
    assert_eq!(reply, refused(Error::NoSuchRequest));
    second.read();
    assert_eq!(second.replies, [(10, Reply::Ok)]);
    assert_eq!(app.events(), [Event::GrantChanged(GrantState::Active)]);
    assert_eq!(bench.os.logged(), ["GrantEnded", "Grant"]);
    assert_eq!(bench.os.open(), 1);
}

#[test]
fn a_program_approves_one_request_at_a_time() {
    let bench = Bench::new();
    let mut apps = [APP, APP].map(|who| bench.connect(who));
    let [one, other] = apps.each_mut().map(Conn::request_grant);
    let mut approver = bench.connect(OTHER);
    let Step::Work(job) = approver.send(&Request::Approve { request: one }) else {
        panic!("nothing to do");
    };
    // Both approvals would need this program, and its end would end only one of them.
    let reply = approver.ask(Request::Approve { request: other });
    assert_eq!(reply, refused(Error::Busy));
    bench.hub.run(*job);
    assert_eq!(apps[0].grant(), GrantState::Active);
    assert_eq!(apps[1].grant(), GrantState::Pending);
}

#[test]
fn two_programs_cannot_approve_the_same_request() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let approve = Request::Approve { request };
    let mut first = bench.connect(APPROVER);
    let mut second = bench.connect(OTHER);
    let Step::Work(job) = first.send(&approve) else {
        panic!("nothing to do");
    };
    assert_eq!(second.ask(approve), refused(Error::NoSuchRequest));
    bench.hub.run(*job);
    assert_eq!(first.answer(), Some(Reply::Ok));
    assert_eq!(app.grant(), GrantState::Active);
}

#[test]
fn a_program_of_artificial_intelligence_gets_no_approval() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    for is_administrator in [false, true] {
        let mut assistant = bench.connect(Who {
            role: Role::Mcp,
            is_administrator,
            ..APP
        });
        let reply = assistant.ask(Request::RequestGrant);
        assert_eq!(reply, refused(Error::Unsupported));
        assert_eq!(assistant.grant(), GrantState::None);
        // It cannot give one either.
        let reply = assistant.ask(Request::Approve { request });
        let expected = if is_administrator {
            Error::Unsupported
        } else {
            Error::NotElevated
        };
        assert_eq!(reply, refused(expected));
    }
    assert_eq!(app.grant(), GrantState::Pending);
}

#[test]
fn only_our_programs_can_ask_for_an_approval() {
    let bench = Bench::new();
    let mut foreign = bench.connect(Who {
        is_tasklumen: false,
        ..APP
    });
    let reply = foreign.ask(Request::RequestGrant);
    assert_eq!(reply, refused(Error::ClientNotEligible));
    assert_eq!(foreign.grant(), GrantState::None);
    assert_eq!(bench.os.logged(), ["GrantRefused"]);
}

#[test]
fn the_program_that_approves_sees_for_whom() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let request = app.request_grant();
    let mut approver = bench.connect(APPROVER);
    let reply = approver.ask(Request::InspectGrant { request });
    let expected = Reply::GrantTarget {
        client: app.program.id,
        session: 1,
    };
    assert_eq!(reply, expected);
    // While the user thinks about it, the app closes the pipe.
    app.leave();
    let reply = approver.ask(Request::Approve { request });
    assert_eq!(reply, refused(Error::NoSuchRequest));
}

#[test]
fn a_program_that_has_ended_gets_no_approval() {
    for is_late in [false, true] {
        let bench = Bench::new();
        let mut app = bench.connect(APP);
        let request = app.request_grant();
        let mut approver = bench.connect(APPROVER);
        // Another program still holds its end of the pipe, so the connection is there.
        let program = app.program.clone();
        let end = move || program.is_running.store(false, Ordering::Relaxed);
        if is_late {
            // Only while Windows is asked for the rights.
            bench.os.at_every_step(move |_| end());
        } else {
            end();
        }
        let reply = approver.ask(Request::Approve { request });
        assert_eq!(reply, refused(Error::NoSuchRequest));
        assert_eq!(bench.os.open(), 0);
    }
}

#[test]
fn the_program_of_another_administrator_holds_the_approval() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let mut approver = bench.approve_as(&mut app, OTHER);
    assert!(!approver.is_closed());
    // It stands for this one only.
    let mut second = bench.connect(APP);
    let request = second.request_grant();
    let reply = approver.ask(Request::Approve { request });
    assert_eq!(reply, refused(Error::Busy));

    approver.leave();
    assert_eq!(app.events(), [Event::GrantChanged(GrantState::None)]);
    assert_eq!(second.grant(), GrantState::Pending);

    // And the other way round: it learns when it is not needed any more.
    let mut approver = bench.approve_as(&mut app, OTHER);
    assert_eq!(app.ask(Request::DropGrant), Reply::Ok);
    assert!(approver.is_closed());
}

#[test]
fn the_program_of_the_same_user_is_done_after_the_approval() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    let mut approver = bench.approve_as(&mut app, APPROVER);
    assert!(approver.is_closed());
    approver.leave();
    assert_eq!(app.events(), []);
    assert_eq!(app.grant(), GrantState::Active);
}

#[test]
fn a_client_with_administrator_rights_approves_by_itself() {
    let bench = Bench::new();
    let elevated = Who {
        is_administrator: true,
        is_tasklumen: false,
        ..APP
    };
    let mut app = bench.connect(elevated);
    let reply = app.ask(Request::RequestGrant);
    assert_eq!(reply, Reply::Grant(GrantState::Active));
    assert_eq!(app.events(), []);
    assert!(!app.is_closed());
    assert_eq!(app.ask(Request::DropGrant), Reply::Ok);

    // Windows does not give out its rights.
    let failure = crate::os::Failure::Win32(5);
    bench.os.pc().fails = Some(("rights", failure));
    let reply = app.ask(Request::RequestGrant);
    assert_eq!(reply, refused(Error::NotElevated));
    assert_eq!(app.events(), []);
    assert_eq!(app.grant(), GrantState::None);
}

#[test]
fn an_approval_whose_rights_have_failed_is_over() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    bench.os.pc().fails = Some(("details", crate::os::Failure::NoRights));
    let reply = app.ask(Request::Details { proc: PROC });
    assert_eq!(reply, refused(Error::NeedGrant));
    assert_eq!(app.events(), [Event::GrantChanged(GrantState::None)]);
    assert_eq!(bench.os.open(), 0);
}

#[test]
fn the_end_of_the_service_ends_every_approval() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let mut silent = bench.arrive(2).unwrap();
    bench.hub.stop();
    assert_eq!(app.events(), [Event::Stopping]);
    assert!(app.is_closed());
    assert_eq!(bench.os.open(), 0);
    // Who has not said who he is gets nothing, not even this.
    assert!(silent.is_closed());
    assert_eq!(silent.events, []);
    assert!(bench.arrive(1).is_none());
    assert!(!bench.hub.is_empty());
    app.leave();
    silent.leave();
    assert!(bench.hub.is_empty());
}

#[test]
fn the_log_says_who_has_asked_and_who_has_approved() {
    let bench = Bench::new();
    let mut app = bench.connect(APP);
    bench.approve_as(&mut app, OTHER);
    let action = Action::Session {
        id: 1,
        op: SessionOp::SignOff,
    };
    let plan = app.prepare(action);
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
    let log = std::mem::take(&mut bench.os.pc().log);
    assert_eq!(log.len(), 2);
    let line = |name: &str| {
        let mut lines = log[1].lines.iter();
        let line = lines.find(|line| line.0 == name);
        line.map(|line| line.1.clone()).unwrap_or_default()
    };
    assert_eq!(log[1].user, Some(USER));
    assert_eq!(line("requested by"), USER.to_string());
    assert_eq!(line("approved by"), ADMINISTRATOR.to_string());
    assert_eq!(line("action"), "sign out a session");
    assert_eq!(line("target"), "somebody");
    assert_eq!(line("target session"), "1");
    assert_eq!(line("result"), "Done");
}

#[test]
fn an_action_on_nothing_is_a_refused_plan() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let action = Action::Service {
        id: EntryId([1; 16]),
        op: tasklumen_ipc::msg::ServiceOp::Stop,
    };
    let plan = app.prepare(action);
    let gone = tasklumen_ipc::msg::Refusal::Gone;
    let check = tasklumen_ipc::msg::TargetCheck::Refused(gone);
    assert_eq!(plan.targets[0].check, check);
    assert_eq!(app.commit(&plan), Err(Error::Refused(gone)));
    // The refusal is written down once. The second one is too soon after it.
    assert_eq!(bench.os.logged(), ["Grant", "ActionRefused"]);
}
