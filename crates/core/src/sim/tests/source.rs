//! The simulated PC as the screen sees it: snapshots, wake-ups, questions and answers.

use super::{
    meter::{Meter, START},
    ordinary, story,
};
use crate::{
    model::{
        Answer, Consumer, Found, IconOf, Lockers, Mono, ProbeSource, ProcId, Proto, Query, Refused,
    },
    sim::{Pc, SimProbe, Story, answers::answer, collect::service_rows, pc::NIC, world::World},
};

/// The time of the PC, so many milliseconds after the story began.
pub(super) fn after(probe: &SimProbe, ms: u64) -> Mono {
    Mono(probe.begins().0 + ms)
}

#[test]
fn a_snapshot_comes_when_something_was_read() {
    let probe = SimProbe::new(Story::Calm, 7, START);
    let bell = probe.subscribe(Consumer::Window);
    assert!(probe.latest().is_none());
    let mut news = Vec::new();
    for ms in (0..=3000).step_by(50) {
        probe.pump(after(&probe, ms));
        if bell.try_recv().is_ok() {
            let snapshot = probe.latest().expect("somebody was woken");
            assert_eq!(snapshot.at, after(&probe, ms));
            assert!(snapshot.verdict.is_some());
            news.push((ms, snapshot.seq));
        }
    }
    assert_eq!(news, [(0, 1), (150, 2), (1000, 3), (2000, 4), (3000, 5)]);
    // A clock that stands still or goes back changes nothing.
    probe.pump(after(&probe, 3000));
    probe.pump(after(&probe, 10));
    assert!(bell.try_recv().is_err());
}

#[test]
fn a_question_has_one_answer_and_wakes_who_asked() {
    let probe = SimProbe::new(Story::Calm, 7, START);
    // Nothing is known before the first reading.
    let early = probe.request(Consumer::Window, Query::StartupItems);
    assert!(probe.take(early).is_none());
    probe.pump(probe.begins());
    let found = probe.take(early);
    assert!(matches!(
        found,
        Some(Answer {
            done: true,
            result: Ok(Found::Startup(_))
        })
    ));
    assert!(probe.take(early).is_none());

    let window = probe.subscribe(Consumer::Window);
    let other = probe.subscribe(Consumer::Cli);
    let ask = || probe.request(Consumer::Window, Query::StartupItems);
    let id = ask();
    assert!(window.try_recv().is_ok() && other.try_recv().is_err());
    probe.cancel(id);
    assert!(probe.take(id).is_none());
}

fn ask(world: &World, query: Query) -> Result<Found, Refused> {
    let answer = answer(&query, world, Mono(0));
    assert!(answer.done);
    answer.result
}

fn lockers(world: &World, path: &str, network_ok: bool, below: bool) -> Result<Lockers, Refused> {
    let query = Query::FileLockers {
        path: path.into(),
        network_ok,
        below,
    };
    ask(world, query).map(|found| match found {
        Found::Lockers(lockers) => lockers,
        other => panic!("{other:?}"),
    })
}

#[test]
fn it_says_who_has_a_file_open() {
    let meter = Meter::new(&ordinary(Pc::desktop()), 1);
    let world = meter.world();
    for path in [
        "plan.pdf",
        r"C:plan.pdf",
        r"C:\what?.pdf",
        r"\\.\C:",
        r"\\?\C:\plan.pdf",
    ] {
        let refused = lockers(world, path, true, false);
        assert_eq!(refused, Err(Refused::NotAPath), "{path}");
    }
    let refused = lockers(world, r"Q:\plan.pdf", false, false);
    assert_eq!(refused, Err(Refused::NotFound));
    // The name of the user must not leave the PC without a question.
    let share = r"\\harbour\papers\plan.pdf";
    let server = "harbour".to_owned();
    let refused = lockers(world, share, false, false);
    assert_eq!(refused, Err(Refused::LeavesThisPc { server }));
    assert_eq!(lockers(world, share, true, false), Err(Refused::NotFound));

    let who = |found: Result<Lockers, Refused>| -> Vec<&str> {
        let found = found.expect("it is a path").found.into_iter();
        found
            .map(|locker| {
                let mut processes = world.processes.iter();
                let process = processes.find(|process| process.id == locker.proc);
                &*world.units[process.expect("it runs").unit].name
            })
            .collect()
    };
    let path = r"C:\Users\robin\Documents\Plan.PDF";
    assert_eq!(who(lockers(world, path, false, false)), ["Foldaway PDF"]);
    assert!(who(lockers(world, r"C:\Windows\notes.txt", false, false)).is_empty());
    let folder = lockers(world, r"C:\Users\robin\Documents", false, true);
    assert!(who(folder).contains(&"Harbor Sync"));
}

#[test]
fn it_tells_about_processes_and_services() {
    let meter = Meter::new(&ordinary(Pc::desktop()), 1);
    let world = meter.world();
    for process in &world.processes {
        let Ok(Found::Process(details)) = ask(world, Query::ProcDetails(process.id)) else {
            panic!("{process:?}");
        };
        assert_eq!(details.id, process.id);
        assert_eq!(details.services.len(), process.card.services.len());
        assert_eq!(
            details.version.value().is_some(),
            process.card.path.is_some()
        );
    }
    let ended = ProcId { pid: 4, start: 1 };
    assert_eq!(ask(world, Query::ProcDetails(ended)), Err(Refused::Ended));

    let names: Vec<_> = service_rows(world)
        .into_iter()
        .map(|row| row.name)
        .collect();
    for name in &names {
        let found = ask(world, Query::ServiceConfig(name.clone()));
        let Ok(Found::Service(details)) = found else {
            panic!("{name}");
        };
        assert_eq!(details.name, *name);
        assert!(details.command_line.value().is_some(), "{name}");
        // Each of these is a link to another service.
        for others in [&details.needs, &details.needed_by] {
            let others = others.value().expect("it is known");
            assert!(
                others.iter().all(|other| names.contains(other)),
                "{name}: {others:?}"
            );
        }
    }
    let unknown = Query::ServiceConfig("Nonsense".into());
    assert_eq!(ask(world, unknown), Err(Refused::NotFound));
}

#[test]
fn it_tells_about_startup_ports_icons_and_wireless_networks() {
    let meter = Meter::new(&ordinary(Pc::laptop()), 1);
    let world = meter.world();
    let runs = |id: ProcId| world.processes.iter().any(|process| process.id == id);

    let Ok(Found::Startup(items)) = ask(world, Query::StartupItems) else {
        panic!("no list");
    };
    assert!(items.len() >= 5 && items.iter().all(|item| item.running.is_some_and(runs)));
    assert!(items.iter().any(|item| item.disabled_at.is_some()));
    for item in &items {
        assert_eq!(item.enabled.value(), Some(&item.disabled_at.is_none()));
    }

    let ports = |port, proto| match ask(world, Query::PortOwners { port, proto }) {
        Ok(Found::Ports(rows)) => rows,
        other => panic!("{other:?}"),
    };
    let all = ports(None, None);
    let port = all[0].local.port();
    let one = ports(Some(port), Some(all[0].proto));
    assert!(one.len() < all.len() && one.contains(&all[0]));
    assert!(one.iter().all(|row| row.local.port() == port));
    assert!(ports(None, Some(Proto::Udp)).len() < all.len());
    assert!(ports(Some(1), None).is_empty());

    // A program looks the same whether it runs or only its file is known.
    let process = world.processes.iter().find(|process| {
        let app = world.units[process.unit].app;
        app.is_some() && process.card.path.is_some()
    });
    let process = process.expect("there are apps");
    let path = process.card.path.clone().expect("it has one");
    let icon = |of| ask(world, Query::Icon { of, size: 32 });
    let running = icon(IconOf::Process(process.id));
    assert!(running.is_ok() && running == icon(IconOf::Program(path)));

    let wireless = |world| ask(world, Query::WiFi(NIC));
    assert!(wireless(world).is_ok());
    let meter = Meter::new(&ordinary(Pc::desktop()), 1);
    assert_eq!(wireless(meter.world()), Err(Refused::NotFound));
}

#[test]
fn the_user_can_end_an_app_but_not_windows() {
    let scenario = story("a video is made while the user does something else");
    let mut meter = Meter::new(&scenario, 1);
    meter.run(10);
    assert!(meter.measured.load > 0.85);
    let of_unit = |meter: &Meter, name: &str| -> Vec<ProcId> {
        let world = meter.world();
        let members = world.processes.iter();
        members
            .filter(|process| *world.units[process.unit].name == *name)
            .map(|process| process.id)
            .collect()
    };

    for name in ["System", "csrss.exe", "MsMpEng.exe", "Tasklumen"] {
        let id = of_unit(&meter, name)[0];
        let refused = meter.play.world.end_process(id);
        assert_eq!(refused, Err(Refused::AccessDenied), "{name}");
    }
    // One tab closes alone.
    let browser = of_unit(&meter, "Northwind Browser");
    let tab = *browser.last().expect("it runs");
    assert_eq!(meter.play.world.end_process(tab), Ok(()));
    assert_eq!(meter.play.world.end_process(tab), Err(Refused::Ended));
    let left = of_unit(&meter, "Northwind Browser");
    assert_eq!(left, browser[..browser.len() - 1]);

    let video = of_unit(&meter, "Lanternfish Video");
    assert_eq!(meter.play.world.end_process(video[0]), Ok(()));
    meter.read(11_000);
    meter.read(12_000);
    assert!(of_unit(&meter, "Lanternfish Video").is_empty());
    assert!(meter.measured.load < 0.4, "{}", meter.measured.load);
}
