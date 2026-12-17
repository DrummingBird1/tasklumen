//! Setup is stopped at every possible place, by its own end or by a power cut. Whatever comes
//! next, one whole version is there afterwards, or nothing at all.

use crate::fake::{FakePc, Package, Snapshot, last_result, order, version};
use crate::install::{self, Done};
use crate::journal::Journal;
use crate::repair;
use crate::steps::{Change, Failed};
use crate::system::{App, System};
use crate::uninstall;
use crate::upgrade;
use proptest::prelude::*;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::registry::Registry;

const OLD: &str = "1.4.0";
/// It has one file, one task and one right of its service more.
const NEW: &str = "2.0.0";

fn package(text: &str) -> Package {
    let package = Package::new(text).unchanged(file::SHIM);
    if text == NEW {
        package.and("more.txt")
    } else {
        package
    }
}

/// The setup program of the version in use changes to this one.
fn apply(pc: &FakePc, text: &str) -> Result<(), Failed> {
    let old = upgrade::installed(&pc.machine)?;
    let package = package(text);
    let files = package.files();
    upgrade::run(
        pc,
        &Change::of(old, version(text)).with(&files, order(text)),
    )
}

/// Somebody starts the download.
fn install(pc: &FakePc, text: &str) -> Result<Done, Failed> {
    install::run(
        pc,
        &version(text),
        &package(text).files(),
        order(text),
        Some(true),
    )
}

/// This version runs, also instead of Windows Task Manager, and no other one was ever there.
fn running(text: &str) -> FakePc {
    FakePc::with(text, &package(text))
}

/// The same without the replacement.
fn just_installed(text: &str) -> FakePc {
    let pc = FakePc::new();
    assert_eq!(install(&pc, text), Ok(Done::Installed));
    pc
}

fn nothing() -> Snapshot {
    let mut snapshot = FakePc::new().snapshot();
    // The folder and the lock, which every setup creates.
    snapshot.0.retain(|name, _| !name.contains("Program Files"));
    snapshot
}

/// The PC is in exactly one of these states. Returns in which.
#[track_caller]
fn one_of(pc: &FakePc, states: &[&Snapshot], when: usize) -> usize {
    let now = pc.snapshot();
    let found = states.iter().position(|state| now == **state);
    found.unwrap_or_else(|| {
        let all = states.iter().map(|state| now.differences(state));
        let nearest = all.min_by_key(String::len).unwrap();
        panic!("after {when} changes:\n{nearest}")
    })
}

/// Lets `act` work on a new PC and stops it after 0, 1, 2 and more changes, until it reaches its
/// end. `then` gets the PC as it was at that moment.
fn at_every_change(
    pc: impl Fn() -> FakePc,
    act: impl Fn(&FakePc),
    mut then: impl FnMut(usize, &FakePc),
) {
    for changes in 0.. {
        let pc = pc();
        pc.stop_after(changes);
        act(&pc);
        then(changes, &pc);
        if !pc.has_stopped() {
            assert!(changes > 20, "this was no change at all");
            return;
        }
    }
}

/// Every state in which the PC can be afterwards: only setup has ended, or the power went.
fn after(pc: &FakePc) -> impl Iterator<Item = FakePc> {
    [pc.after_crash()].into_iter().chain(pc.after_power_cut())
}

#[test]
fn an_interrupted_upgrade_ends_with_one_whole_version() {
    let (old, new) = (running(OLD).snapshot(), running(NEW).snapshot());
    let mut ends = [0, 0];
    at_every_change(
        || running(OLD),
        |pc| _ = apply(pc, NEW),
        |changes, pc| {
            for pc in after(pc) {
                // Whoever asks for a task manager meanwhile gets one.
                pc.after_restart().check_promises();
                repair::run(&pc).unwrap_or_else(|error| panic!("after {changes}: {error}"));
                ends[one_of(&pc, &[&old, &new], changes)] += 1;
                pc.check_promises();
                assert_eq!(Journal::read(&pc.machine), Ok(None));
            }
        },
    );
    assert!(ends[0] > 50 && ends[1] > 20, "{ends:?}");
}

#[test]
fn an_interrupted_repair_can_be_repaired() {
    let (old, new) = (running(OLD).snapshot(), running(NEW).snapshot());
    at_every_change(
        || running(OLD),
        |pc| _ = apply(pc, NEW),
        |changes, pc| {
            at_every_change(
                || pc.after_crash(),
                |pc| _ = repair::run(pc),
                |_, pc| {
                    for pc in [pc.after_crash(), pc.after_restart()] {
                        pc.after_restart().check_promises();
                        repair::run(&pc).unwrap();
                        one_of(&pc, &[&old, &new], changes);
                    }
                },
            );
        },
    );
}

#[test]
fn an_interrupted_first_install_leaves_nothing() {
    let (nothing, new) = (nothing(), just_installed(NEW).snapshot());
    at_every_change(
        FakePc::new,
        |pc| _ = install(pc, NEW),
        |changes, pc| {
            for pc in after(pc) {
                let again = pc.after_crash();
                assert!(install(&again, NEW).is_ok(), "after {changes}");
                one_of(&again, &[&new], changes);

                repair::run(&pc).unwrap();
                one_of(&pc, &[&nothing, &new], changes);
            }
        },
    );
}

#[test]
fn an_interrupted_uninstall_is_finished() {
    let (nothing, old) = (nothing(), just_installed(OLD).snapshot());
    at_every_change(
        || running(OLD),
        |pc| _ = uninstall::run(pc),
        |changes, pc| {
            for pc in after(pc) {
                pc.after_restart().check_promises();
                // Or somebody wants it back.
                let again = pc.after_crash();
                assert!(install(&again, OLD).is_ok(), "after {changes}");
                let _ = again.turn_replacement_off();
                one_of(&again, &[&old], changes);

                uninstall::run(&pc).unwrap();
                one_of(&pc, &[&nothing], changes);
            }
        },
    );
}

#[test]
fn the_same_version_again_can_be_interrupted() {
    let old = running(OLD).snapshot();
    let damaged = || {
        let pc = running(OLD);
        // What an antivirus does.
        pc.files.delete(&pc.path(&version(OLD), file::SERVICE));
        pc.files.delete(&pc.path(&version(OLD), file::LIST));
        pc.after_crash()
    };
    at_every_change(
        damaged,
        |pc| _ = install(pc, OLD),
        |changes, pc| {
            for pc in after(pc) {
                assert_eq!(install(&pc, OLD), Ok(Done::Mended));
                one_of(&pc, &[&old], changes);
            }
        },
    );
}

/// Lets one change after the other fail, until there are no more.
fn at_every_error<T>(
    pc: impl Fn() -> FakePc,
    act: impl Fn(&FakePc) -> Result<T, Failed>,
    mut then: impl FnMut(usize, &FakePc, Failed),
) {
    for change in 1.. {
        let pc = pc();
        pc.fail_at(change);
        let result = act(&pc);
        if !pc.has_failed() {
            assert!(change > 20 && result.is_ok());
            return;
        }
        if let Err(failed) = result {
            then(change, &pc, failed);
        }
    }
}

#[test]
fn one_error_leads_back_to_the_old_version() {
    let (old, new) = (running(OLD).snapshot(), running(NEW).snapshot());
    let mut ends = [0, 0];
    at_every_error(
        || running(OLD),
        |pc| apply(pc, NEW),
        |change, pc, failed| match failed {
            Failed::Undone(problem) => {
                ends[0] += 1;
                one_of(pc, &[&old], change);
                assert_eq!(Journal::read(&pc.machine), Ok(None));
                assert_eq!(pc.rest.borrow().app, Some(App::Installed(version(OLD))));
                let result = last_result(pc).unwrap_or_default();
                assert!(result.ends_with(&problem.to_string()), "{change}: {result}");
            }
            Failed::Unfinished(_) => {
                ends[1] += 1;
                pc.check_promises();
                let next = pc.after_crash();
                repair::run(&next).unwrap();
                one_of(&next, &[&new], change);
            }
            Failed::Stuck(..) => panic!("error {change}: {failed}"),
        },
    );
    assert!(ends[0] > 40 && ends[1] > 10, "{ends:?}");
}

#[test]
fn one_error_in_a_first_install_leaves_nothing() {
    let (nothing, new) = (nothing(), just_installed(NEW).snapshot());
    at_every_error(
        FakePc::new,
        |pc| install(pc, NEW),
        |change, pc, failed| match failed {
            Failed::Undone(_) => {
                one_of(pc, &[&nothing], change);
            }
            _ => {
                let next = pc.after_crash();
                repair::run(&next).unwrap();
                one_of(&next, &[&nothing, &new], change);
            }
        },
    );
}

/// What happens to a PC over the years.
#[derive(Clone, Copy, Debug)]
enum Event {
    Install(&'static str),
    Apply(&'static str),
    Repair,
    Uninstall,
    /// An antivirus removes one of our files.
    Lose(usize),
    StartApp,
    TurnReplacementOn,
}

fn event() -> impl Strategy<Value = Event> {
    let version = prop_oneof![Just(OLD), Just(NEW)];
    prop_oneof![
        3 => version.clone().prop_map(Event::Install),
        3 => version.prop_map(Event::Apply),
        1 => Just(Event::Repair),
        1 => Just(Event::Uninstall),
        1 => (0..file::PROGRAMS.len()).prop_map(Event::Lose),
        1 => Just(Event::StartApp),
        1 => Just(Event::TurnReplacementOn),
    ]
}

fn happen(pc: &FakePc, event: Event) {
    let installed = upgrade::installed(&pc.machine).ok().flatten();
    let is_open = Journal::read(&pc.machine) != Ok(None);
    let has_launcher = pc.files.text(&pc.install().launcher()).is_some();
    match (event, installed) {
        (Event::Install(text), _) => _ = install(pc, text),
        // The installed setup refuses everything else.
        (Event::Apply(text), Some(installed)) if !is_open && installed != version(text) => {
            _ = apply(pc, text);
        }
        (Event::Repair, _) => _ = repair::run(pc),
        (Event::Uninstall, _) => _ = uninstall::run(pc),
        (Event::Lose(number), Some(installed)) => {
            pc.files
                .delete(&pc.path(&installed, file::PROGRAMS[number]));
        }
        (Event::StartApp, Some(installed)) if !is_open && pc.app() == Ok(App::Nobody) => {
            if pc.files.text(&pc.path(&installed, file::APP)).is_some() {
                let _ = pc.start_app(&installed);
            }
        }
        (Event::TurnReplacementOn, Some(_)) if !is_open && has_launcher => {
            pc.turn_replacement_on();
        }
        _ => {}
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever was done and however it ended: the next install works, and after an uninstall
    /// nothing is left.
    #[test]
    fn no_past_spoils_the_future(
        past in prop::collection::vec((event(), prop::option::of(0..120_usize), 0..40_usize), 1..7),
        last in prop_oneof![Just(OLD), Just(NEW)],
    ) {
        let mut pc = FakePc::new();
        // To every question, such as the one about an older version.
        pc.manners.borrow_mut().answer = true;
        for (event, stop, state) in past {
            if let Some(stop) = stop {
                pc.stop_after(stop);
            }
            happen(&pc, event);
            let states: Vec<_> = after(&pc).collect();
            let count = states.len();
            pc = states.into_iter().nth(state % count).unwrap();
        }
        let result = install(&pc, last);
        prop_assert!(result.is_ok(), "{result:?}");
        let _ = pc.turn_replacement_off();
        // It may be the one of a newer version.
        let key = tasklumen_ipc::names::registry::MACHINE;
        let highest = tasklumen_ipc::names::registry::MAX_SEQ;
        let wanted = just_installed(last);
        for pc in [&pc, &wanted] {
            pc.machine.delete(key, highest).unwrap();
        }
        prop_assert_eq!(pc.snapshot().differences(&wanted.snapshot()), "");

        uninstall::run(&pc.after_crash()).unwrap();
        let gone = pc.after_crash();
        uninstall::run(&gone).unwrap();
        prop_assert_eq!(gone.snapshot().differences(&nothing()), "");
    }
}
