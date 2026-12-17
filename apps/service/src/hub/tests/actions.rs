//! What is done to whom, and what is left alone.

use super::*;
use crate::fake::{ADMINISTRATOR, entry_id};
use crate::os::{Failure, SessionChange};
use tasklumen_ipc::msg::{
    Priority, Refusal, ServiceOp, SessionOp, StartupSource, TargetCheck, TargetId, TargetResult,
    Warning,
};

/// The numbers of the processes in a plan, and what the checks say.
fn checks(plan: &Plan) -> Vec<(u32, TargetCheck)> {
    let targets = plan.targets.iter().map(|target| match target.what {
        TargetId::Proc(id) => (id.pid, target.check),
        what => panic!("{what:?}"),
    });
    targets.collect()
}

fn left(bench: &Bench) -> Vec<u32> {
    let pc = bench.os.pc();
    pc.processes.iter().map(|process| process.id.pid).collect()
}

fn end(pid: u32, start: u64) -> Action {
    let proc = ProcId { pid, start };
    Action::EndProcess { proc }
}

#[test]
fn a_new_process_with_the_same_number_survives() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    let plan = app.prepare(end(8, 80));
    assert_eq!(checks(&plan), [(8, TargetCheck::Ok)]);
    // The target ends, and Windows gives its number to somebody else.
    bench.os.pc().processes = vec![running(8, 90, 4)];
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::AlreadyGone]));
    assert_eq!(bench.os.done(), [""; 0]);
    assert_eq!(left(&bench), [8]);
}

#[test]
fn a_process_with_another_start_time_is_not_the_one() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    for (action, refusal) in [
        (end(8, 81), Refusal::IdentityChanged),
        (end(9, 80), Refusal::Gone),
    ] {
        let plan = app.prepare(action);
        assert_eq!(checks(&plan)[0].1, TargetCheck::Refused(refusal));
        let expected = Err(Error::Refused(refusal));
        assert_eq!(app.commit(&plan), expected);
        bench.wait(Duration::from_secs(1));
    }
    assert_eq!(left(&bench), [8]);
    assert_eq!(bench.os.open(), 1);
}

#[test]
fn what_cannot_be_checked_is_refused() {
    let process = end(8, 80);
    let service_action = Action::Service {
        id: entry_id("a"),
        op: ServiceOp::Stop,
    };
    let session = Action::Session {
        id: 1,
        op: SessionOp::SignOff,
    };
    let startup = Action::StartupToggle {
        source: StartupSource::Run64,
        id: entry_id("a"),
        enabled: false,
    };
    for (step, action) in [
        ("processes", &process),
        ("services", &process),
        ("pin", &process),
        ("services", &service_action),
        ("check service", &service_action),
        ("dependents", &service_action),
        ("signed in", &session),
        ("startup entries", &startup),
    ] {
        for failure in [
            Failure::Win32(1450),
            Failure::TimedOut,
            Failure::Refused(Refusal::CheckFailed),
        ] {
            let bench = Bench::new();
            let mut app = bench.connect_approved();
            let mut pc = bench.os.pc();
            pc.processes = vec![running(8, 80, 4)];
            pc.services = vec![service("a", &[])];
            pc.startup = vec![(StartupSource::Run64, "a".into(), true)];
            pc.fails = Some((step, failure));
            drop(pc);
            let plan = app.prepare(action.clone());
            let refused = TargetCheck::Refused(Refusal::CheckFailed);
            assert_eq!(plan.targets[0].check, refused, "{step}");
            let expected = Err(Error::Refused(Refusal::CheckFailed));
            assert_eq!(app.commit(&plan), expected);
            assert_eq!(bench.os.done(), [""; 0]);
        }
    }
}

#[test]
fn what_cannot_be_checked_again_is_left_alone() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    let plan = app.prepare(end(8, 80));
    // It has become critical since the user has seen the plan.
    bench.os.pc().processes[0].refusal = Some(Refusal::Critical);
    let expected = vec![Outcome::Refused(Refusal::Critical)];
    assert_eq!(app.commit(&plan), Ok(expected));
    assert_eq!(left(&bench), [8]);
}

#[test]
fn a_process_that_the_user_would_not_recognize_is_refused() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    // It starts when the list has been read already, so there is no name for it.
    let os = bench.os.clone();
    bench.os.at_every_step(move |step| {
        if step == "pin" {
            os.pc().processes = vec![running(8, 80, 4)];
        }
    });
    let plan = app.prepare(end(8, 80));
    let refused = TargetCheck::Refused(Refusal::CheckFailed);
    assert_eq!(checks(&plan), [(8, refused)]);
    assert_eq!(bench.os.open(), 1);
}

#[test]
fn plans_end_with_the_approval() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    let plan = app.prepare(end(8, 80));
    assert_eq!(bench.os.open(), 2);
    assert_eq!(app.ask(Request::DropGrant), Reply::Ok);
    assert_eq!(bench.os.open(), 0);
    // Another approval is not for this plan.
    bench.approve(&mut app);
    assert_eq!(app.commit(&plan), Err(Error::Expired));
    assert_eq!(left(&bench), [8]);
}

#[test]
fn a_plan_that_comes_after_the_approval_is_not_kept() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    // The user signs out after the last check.
    let hub = bench.hub.clone();
    bench.os.at_every_step(move |step| {
        if step == "user" {
            hub.session_changed(1, SessionChange::SignedOut);
        }
    });
    let action = end(8, 80);
    let reply = app.ask(Request::Prepare { action });
    assert_eq!(reply, refused(Error::NeedGrant));
    assert_eq!(bench.os.open(), 0);
}

#[test]
fn the_user_hears_whose_process_it_is() {
    let bench = Bench::new();
    let system = Running {
        user: Sid::SYSTEM,
        ..running(8, 80, 4)
    };
    let other = Running {
        user: ADMINISTRATOR,
        ..running(12, 80, 4)
    };
    bench.os.pc().processes = vec![system, other, running(500, 80, 4)];
    bench.os.pc().services = vec![service("a", &[])];
    let mut app = bench.connect_approved();
    for (pid, warning) in [
        (8, Warning::SystemAccount),
        (12, Warning::OtherUser),
        (500, Warning::HostsServices),
    ] {
        let plan = app.prepare(end(pid, 80));
        assert_eq!(checks(&plan), [(pid, TargetCheck::Warn(warning))]);
    }
}

#[test]
fn neither_the_service_nor_its_client_is_a_target() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let own = app.program.id;
    for id in [
        own,
        ProcId {
            pid: std::process::id(),
            start: 1,
        },
    ] {
        bench.os.pc().processes.push(Running {
            id,
            ..running(0, 0, 4)
        });
        let plan = app.prepare(end(id.pid, id.start));
        let refused = TargetCheck::Refused(Refusal::SelfTarget);
        assert_eq!(checks(&plan), [(id.pid, refused)]);
    }
}

/// 10 has started 12 and 18. 12 has started 14, and 18 has started 20.
fn family() -> Vec<Running> {
    vec![
        // Its parent had the number 10 before, so it is a stranger.
        running(16, 50, 10),
        running(10, 100, 4),
        running(12, 110, 10),
        Running {
            refusal: Some(Refusal::Protected),
            ..running(18, 130, 10)
        },
        running(20, 140, 18),
        running(14, 120, 12),
    ]
}

const ROOT: Action = Action::EndTree {
    root: ProcId {
        pid: 10,
        start: 100,
    },
};

#[test]
fn a_tree_ends_with_its_children_and_without_strangers() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    let mut app = bench.connect_approved();
    let plan = app.prepare(ROOT);
    let protected = TargetCheck::Refused(Refusal::Protected);
    let expected = [
        (10, TargetCheck::Ok),
        (12, TargetCheck::Ok),
        (18, protected),
        (14, TargetCheck::Ok),
    ];
    assert_eq!(checks(&plan), expected);
    // The three that can end, and the approval.
    assert_eq!(bench.os.open(), 4);

    // While they end, one of them starts another one.
    let os = bench.os.clone();
    bench.os.at_every_step(move |step| {
        let mut pc = os.pc();
        if step == "change" && pc.done.len() == 1 {
            pc.processes.push(running(22, 200, 12));
        }
    });
    let late = Outcome::Refused(Refusal::CheckFailed);
    let expected = vec![Outcome::Done, Outcome::Done, Outcome::Done, late];
    assert_eq!(app.commit(&plan), Ok(expected));
    assert_eq!(bench.os.done(), ["End 10", "End 12", "End 14"]);
    assert_eq!(left(&bench), [16, 18, 20, 22]);
    assert_eq!(bench.os.open(), 1);
}

#[test]
fn a_process_ends_and_its_children_stay() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    let mut app = bench.connect_approved();
    let plan = app.prepare(end(10, 100));
    assert_eq!(checks(&plan), [(10, TargetCheck::Ok)]);
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
    assert_eq!(left(&bench), [16, 12, 18, 20, 14]);
}

#[test]
fn a_root_that_is_refused_protects_its_children() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    bench.os.pc().processes[1].refusal = Some(Refusal::Critical);
    let mut app = bench.connect_approved();
    let plan = app.prepare(ROOT);
    let critical = TargetCheck::Refused(Refusal::Critical);
    assert_eq!(checks(&plan), [(10, critical)]);
    let expected = Err(Error::Refused(Refusal::Critical));
    assert_eq!(app.commit(&plan), expected);
    assert_eq!(left(&bench).len(), 6);
}

#[test]
fn a_tree_can_be_too_large() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    for (children, is_too_large) in [(255, false), (256, true), (300, true)] {
        let children = (0..children).map(|index| running(1000 + index, 200, 10));
        bench.os.pc().processes = children.chain([running(10, 100, 4)]).collect();
        let plan = app.prepare(ROOT);
        if is_too_large {
            let refused = TargetCheck::Refused(Refusal::TooMany);
            assert_eq!(checks(&plan), [(10, refused)]);
        } else {
            assert_eq!(plan.targets.len(), 256);
        }
        app.ask(Request::Cancel { plan: plan.id });
        assert_eq!(bench.os.open(), 1);
    }
}

#[test]
fn every_step_needs_the_approval_anew() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    let mut app = bench.connect_approved();
    let plan = app.prepare(ROOT);
    // The user locks his session while the first one ends.
    let hub = bench.hub.clone();
    bench.os.at_every_step(move |step| {
        if step == "change" {
            hub.session_changed(1, SessionChange::Locked);
        }
    });
    let stopped = Outcome::Refused(Refusal::NotAllowedByAcl);
    let expected = vec![Outcome::Done, stopped, stopped];
    assert_eq!(app.commit(&plan), Ok(expected));
    assert_eq!(bench.os.done(), ["End 10"]);
    let paused = Event::GrantChanged(GrantState::PausedLocked);
    assert_eq!(app.events(), [paused]);
}

#[test]
fn nothing_begins_while_the_user_is_away() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    let mut app = bench.connect_approved();
    let plan = app.prepare(ROOT);
    bench.hub.session_changed(1, SessionChange::Locked);
    assert_eq!(app.commit(&plan), Err(Error::NeedGrant));
    // The plan is still there when he comes back.
    bench.hub.session_changed(1, SessionChange::Unlocked);
    let Step::Work(job) = app.send(&Request::Commit { plan: plan.id }) else {
        panic!("nothing to do");
    };
    // He goes away again before the first step. One answer is enough for all targets.
    bench.hub.session_changed(1, SessionChange::Locked);
    bench.hub.run(*job);
    assert_eq!(app.answer(), Some(refused(Error::NeedGrant)));
    assert_eq!(left(&bench).len(), 6);
}

#[test]
fn a_process_that_does_not_end_is_said_to_be_there() {
    let bench = Bench::new();
    bench.os.pc().processes = family();
    bench.os.pc().processes[1].is_stubborn = true;
    let mut app = bench.connect_approved();
    let plan = app.prepare(ROOT);
    let expected = vec![Outcome::TimedOut, Outcome::Done, Outcome::Done];
    assert_eq!(app.commit(&plan), Ok(expected));
}

#[test]
fn a_process_with_services_is_never_suspended() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(500, 80, 4), running(8, 80, 4)];
    bench.os.pc().services = vec![service("a", &[])];
    let mut app = bench.connect_approved();
    let host = ProcId {
        pid: 500,
        start: 80,
    };
    let hosts = TargetCheck::Refused(Refusal::HostsServices);
    for action in [
        Action::Suspend { proc: host },
        Action::Resume { proc: host },
    ] {
        assert_eq!(checks(&app.prepare(action)), [(500, hosts)]);
    }
    let proc = ProcId { pid: 8, start: 80 };
    let plan = app.prepare(Action::Suspend { proc });
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
    assert_eq!(bench.os.done(), ["Suspend 8"]);

    bench.os.pc().cannot_suspend = true;
    let action = Action::Suspend { proc };
    let reply = app.ask(Request::Prepare { action });
    assert_eq!(reply, refused(Error::Unsupported));
    let class = Priority::High;
    let plan = app.prepare(Action::SetPriority { proc, class });
    bench.wait(Duration::from_secs(1));
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
    assert_eq!(bench.os.done(), ["Priority(High) 8"]);
}

#[test]
fn the_longest_names_reach_the_user_and_the_right_target() {
    let names = [
        "\u{5e9}".repeat(255),
        "\u{754c}".repeat(255),
        "\u{1f680}".repeat(255),
    ];
    for name in names {
        let bench = Bench::new();
        let almost = format!("{name}x");
        let mut pc = bench.os.pc();
        pc.processes = vec![Running {
            name: name.clone(),
            ..running(8, 80, 4)
        }];
        pc.services = vec![service(&almost, &[]), service(&name, &[])];
        let source = StartupSource::CommonFolder;
        pc.startup = vec![
            (source, almost.clone(), true),
            (StartupSource::Run64, name.clone(), true),
            (source, name.clone(), true),
        ];
        drop(pc);
        let mut app = bench.connect_approved();
        let id = entry_id(&name);
        let op = ServiceOp::Stop;
        let enabled = false;
        for action in [
            end(8, 80),
            Action::Service { id, op },
            Action::StartupToggle {
                source,
                id,
                enabled,
            },
        ] {
            let plan = app.prepare(action);
            let shown = &plan.targets[0].name;
            assert!(name.starts_with(shown.s.as_str()));
            assert_eq!(shown.truncated, shown.s.as_str() != name);
            assert_eq!(shown.truncated, name.len() > 768);
            assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done]));
            bench.wait(Duration::from_secs(1));
        }
        assert_eq!(left(&bench), [0; 0]);
        assert_eq!(
            bench.os.done(),
            ["End 8".to_owned(), format!("stop {name}")]
        );
        let pc = bench.os.pc();
        let states: Vec<_> = pc.startup.iter().map(|entry| entry.2).collect();
        assert_eq!(states, [true, true, false]);
    }
}

#[test]
fn a_session_must_still_belong_to_the_same_person() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let on = |id| Action::Session {
        id,
        op: SessionOp::SignOff,
    };
    let core = TargetCheck::Refused(Refusal::CoreWindows);
    assert_eq!(app.prepare(on(0)).targets[0].check, core);
    let gone = TargetCheck::Refused(Refusal::Gone);
    assert_eq!(app.prepare(on(3)).targets[0].check, gone);
    assert_eq!(app.prepare(on(1)).targets[0].check, TargetCheck::Ok);

    let plan = app.prepare(on(2));
    let other = TargetCheck::Warn(Warning::OtherUser);
    assert_eq!(plan.targets[0].check, other);
    // The same account, but it has signed in again since.
    bench.os.pc().sessions.get_mut(&2).unwrap().1.since = 8;
    let expected = Err(Error::Refused(Refusal::IdentityChanged));
    assert_eq!(app.commit(&plan), expected);
    assert_eq!(bench.os.done(), [""; 0]);
}

#[test]
fn an_identifier_that_means_two_entries_means_none() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    let source = StartupSource::Run32;
    let entry = (source, "twice".to_owned(), true);
    bench.os.pc().startup = vec![entry.clone(), entry];
    bench.os.pc().services = vec![service("twice", &[]), service("twice", &[])];
    let id = entry_id("twice");
    let enabled = false;
    for action in [
        Action::StartupToggle {
            source,
            id,
            enabled,
        },
        Action::Service {
            id,
            op: ServiceOp::Stop,
        },
    ] {
        let plan = app.prepare(action);
        let refused = TargetCheck::Refused(Refusal::CheckFailed);
        assert_eq!(plan.targets[0].check, refused);
    }
}

#[test]
fn an_identifier_that_means_another_entry_by_now_means_none() {
    // On this PC both have the same identifier.
    let [name, other] = ["A...............a", "B...............B"];
    assert_eq!(entry_id(name), entry_id(other));
    let bench = Bench::new();
    let source = StartupSource::Run64;
    let install = |name: &str| {
        let mut pc = bench.os.pc();
        pc.startup = vec![(source, name.to_owned(), true)];
        pc.services = vec![service(name, &[])];
    };
    let mut app = bench.connect_approved();
    let id = entry_id(name);
    let enabled = false;
    let op = ServiceOp::Stop;
    for action in [
        Action::StartupToggle {
            source,
            id,
            enabled,
        },
        Action::Service { id, op },
    ] {
        install(name);
        let plan = app.prepare(action);
        assert_eq!(plan.targets[0].check, TargetCheck::Ok);
        install(other);
        let changed = Err(Error::Refused(Refusal::IdentityChanged));
        assert_eq!(app.commit(&plan), changed);
        bench.wait(Duration::from_secs(1));
    }
    assert_eq!(bench.os.done(), [""; 0]);
    assert!(bench.os.pc().startup[0].2);
}

#[test]
fn the_results_name_the_targets() {
    let bench = Bench::new();
    bench.os.pc().processes = vec![running(8, 80, 4)];
    let mut app = bench.connect_approved();
    let plan = app.prepare(end(8, 80));
    let reply = app.ask(Request::Commit { plan: plan.id });
    let Reply::Done { results } = reply else {
        panic!("{reply:?}");
    };
    let expected = TargetResult {
        what: TargetId::Proc(ProcId { pid: 8, start: 80 }),
        outcome: Outcome::Done,
    };
    assert_eq!(*results, [expected]);
}
