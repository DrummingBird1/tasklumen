//! What is done to services, and to those that need them.

use super::*;
use crate::fake::entry_id;
use crate::os::SessionChange;
use tasklumen_ipc::msg::{Refusal, ServiceOp, TargetCheck, Warning};

/// `d` needs `c`, and `c` and `b` need `a`.
fn chain() -> Vec<Installed> {
    vec![
        service("a", &[]),
        service("b", &["a"]),
        service("c", &["a"]),
        service("d", &["c"]),
        service("other", &[]),
    ]
}

fn on(name: &str, op: ServiceOp) -> Action {
    let id = entry_id(name);
    Action::Service { id, op }
}

#[test]
fn a_service_stops_after_those_that_need_it() {
    let bench = Bench::new();
    bench.os.pc().services = chain();
    let mut app = bench.connect_approved();
    let plan = app.prepare(on("a", ServiceOp::Stop));
    let names: Vec<_> = plan.targets.iter().map(|one| one.name.s.as_str()).collect();
    assert_eq!(names, ["b", "d", "c", "a"]);
    let dependents = TargetCheck::Warn(Warning::HasDependents);
    assert_eq!(plan.targets[3].check, dependents);
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done; 4]));
    assert_eq!(bench.os.done(), ["stop b", "stop d", "stop c", "stop a"]);
}

#[test]
fn a_restart_starts_exactly_what_it_has_stopped() {
    let bench = Bench::new();
    bench.os.pc().services = chain();
    // This one did not run before, so it does not run afterwards.
    bench.os.pc().services[1].process = None;
    let mut app = bench.connect_approved();
    let plan = app.prepare(on("a", ServiceOp::Restart));
    assert_eq!(app.commit(&plan), Ok(vec![Outcome::Done; 3]));
    let expected = [
        "stop d", "stop c", "stop a", "start a", "start c", "start d",
    ];
    assert_eq!(bench.os.done(), expected);
}

#[test]
fn a_restart_is_not_left_half_done() {
    let bench = Bench::new();
    bench.os.pc().services = chain();
    let mut app = bench.connect_approved();
    let plan = app.prepare(on("a", ServiceOp::Restart));
    // The approval ends while the second service stops.
    let hub = bench.hub.clone();
    let mut stops = 0;
    bench.os.at_every_step(move |step| {
        if step == "stop" {
            stops += 1;
            if stops == 2 {
                hub.session_changed(1, SessionChange::SignedOut);
            }
        }
    });
    let stopped = Outcome::Refused(Refusal::NotAllowedByAcl);
    let expected = vec![Outcome::Done, Outcome::Done, stopped, Outcome::Win32(1051)];
    assert_eq!(app.commit(&plan), Ok(expected));
    let expected = ["stop b", "stop d", "start d", "start b"];
    assert_eq!(bench.os.done(), expected);
}

#[test]
fn a_service_that_does_not_stop_keeps_the_ones_below_it() {
    let bench = Bench::new();
    bench.os.pc().services = chain();
    bench.os.pc().services[3].is_stubborn = true;
    let mut app = bench.connect_approved();
    let plan = app.prepare(on("a", ServiceOp::Stop));
    let expected = vec![
        Outcome::Done,
        Outcome::TimedOut,
        Outcome::Win32(1051),
        Outcome::Win32(1051),
    ];
    assert_eq!(app.commit(&plan), Ok(expected));
    assert_eq!(bench.os.done(), ["stop b"]);
}

#[test]
fn nothing_stops_if_other_services_need_it_now() {
    for is_new in [true, false] {
        let bench = Bench::new();
        bench.os.pc().services = chain();
        let mut app = bench.connect_approved();
        let plan = app.prepare(on("a", ServiceOp::Stop));
        if is_new {
            bench.os.pc().services.push(service("e", &["a"]));
        } else {
            bench.os.pc().services[1].process = None;
        }
        let expected = Err(Error::Refused(Refusal::IdentityChanged));
        assert_eq!(app.commit(&plan), expected);
        assert_eq!(bench.os.done(), [""; 0]);
    }
}

#[test]
fn too_many_services_can_need_it() {
    let bench = Bench::new();
    let mut app = bench.connect_approved();
    for (others, is_too_many) in [(255, false), (256, true)] {
        let others = (0..others).map(|index| service(&format!("s{index}"), &["a"]));
        bench.os.pc().services = others.chain([service("a", &[])]).collect();
        let plan = app.prepare(on("a", ServiceOp::Stop));
        if is_too_many {
            let refused = TargetCheck::Refused(Refusal::TooMany);
            assert_eq!(plan.targets[0].check, refused);
        } else {
            assert_eq!(plan.targets.len(), 256);
        }
    }
}

#[test]
fn one_service_that_must_not_stop_keeps_all_of_them() {
    let bench = Bench::new();
    let refusal = Refusal::SecuritySoftware;
    bench.os.pc().services = chain();
    bench.os.pc().services[3].refusal = Some(refusal);
    let mut app = bench.connect_approved();
    let stop = app.prepare(on("a", ServiceOp::Stop));
    assert_eq!(stop.targets[1].check, TargetCheck::Refused(refusal));
    // It can still be started.
    let start = app.prepare(on("a", ServiceOp::Start));
    assert_eq!(start.targets.len(), 1);
    assert_eq!(app.commit(&start), Ok(vec![Outcome::Done]));
    assert_eq!(bench.os.done(), ["start a"]);
    // The user has seen a refusal. It holds, also if there is no reason for it any more.
    bench.os.pc().services[3].refusal = None;
    bench.wait(Duration::from_secs(1));
    assert_eq!(app.commit(&stop), Err(Error::Refused(refusal)));
    assert_eq!(bench.os.done(), [""; 0]);
}

#[test]
fn every_service_is_checked_again() {
    for index in 0..4 {
        let bench = Bench::new();
        bench.os.pc().services = chain();
        let mut app = bench.connect_approved();
        let plan = app.prepare(on("a", ServiceOp::Stop));
        let refusal = Refusal::SecuritySoftware;
        bench.os.pc().services[index].refusal = Some(refusal);
        assert_eq!(app.commit(&plan), Err(Error::Refused(refusal)));
        assert_eq!(bench.os.done(), [""; 0]);
    }
}
