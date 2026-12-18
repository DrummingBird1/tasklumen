//! What people and other programs do to an installation, and what setup makes of it.

use crate::fake::{FakePc, Package, last_result, order, version};
use crate::files;
use crate::install::{self, Done};
use crate::journal::{Journal, Operation};
use crate::problem::Problem;
use crate::register;
use crate::repair;
use crate::steps::{Change, Failed};
use crate::system::{App, Disk, Kind, System};
use crate::uninstall::{self, Removed};
use crate::upgrade;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasklumen_ipc::last_result::LastResult;
use tasklumen_ipc::names::{exit, file, registry};
use tasklumen_ipc::win::registry::{Registry, Value};
use tasklumen_update::order::Order;

const OLD: &str = "1.4.0";
const NEW: &str = "2.0.0";

fn running(text: &str) -> FakePc {
    FakePc::with(text, &Package::new(text))
}

fn install(pc: &FakePc, text: &str) -> Result<Done, Failed> {
    let package = Package::new(text);
    install::run(pc, &version(text), &package.files(), order(text), None)
}

fn upgrade(pc: &FakePc, package: &Package) -> Result<(), Failed> {
    let change = Change::of(Some(version(OLD)), version(NEW));
    upgrade::run(pc, &change.with(&package.files(), order(NEW)))
}

fn stable(name: &str) -> PathBuf {
    Path::new(r"C:\Program Files\Tasklumen").join(name)
}

#[track_caller]
fn assert_same(pc: &FakePc, wanted: &FakePc) {
    let differences = pc.snapshot().differences(&wanted.snapshot());
    assert!(differences.is_empty(), "{differences}");
}

/// The old version is as it was, its app runs, and nothing is open.
#[track_caller]
fn assert_undone(pc: &FakePc, result: Result<(), Failed>, reason: &Problem) {
    assert_eq!(result, Err(Failed::Undone(reason.clone())));
    assert_same(pc, &running(OLD));
    assert_eq!(pc.rest.borrow().app, Some(App::Installed(version(OLD))));
    assert_eq!(Journal::read(&pc.machine), Ok(None));
}

#[test]
fn a_new_version_that_does_not_work_is_undone() {
    for (name, fault, step) in [
        (file::ELEVATE, "broken", 3),
        (file::SERVICE, "mute", 4),
        (file::LAUNCHER, "blocked", 5),
        (file::APP, "blind", 8),
    ] {
        let pc = running(OLD);
        let result = upgrade(&pc, &Package::new(NEW).with_fault(name, fault));
        let reason = result.as_ref().unwrap_err().problem().clone();
        assert_undone(&pc, result, &reason);

        let result: LastResult = last_result(&pc).unwrap().parse().unwrap();
        assert_eq!(result.version, version(NEW));
        let failure = result.failure.unwrap();
        assert_eq!((failure.step, failure.reason), (step, reason.to_string()));
    }
}

#[test]
fn a_smaller_version_leaves_nothing_of_a_bigger_one() {
    let pc = running(NEW);
    // Somebody must say that he wants the older one.
    let older = Problem::Older(version(NEW));
    assert_eq!(install(&pc, OLD), Err(Failed::Undone(older)));
    assert_same(&pc, &running(NEW));

    pc.manners.borrow_mut().answer = true;
    assert_eq!(install(&pc, OLD), Ok(Done::Changed));
    let wanted = running(OLD);
    for pc in [&pc, &wanted] {
        // This value never goes back, or an attacker could bring an old hole to this PC.
        let value = pc
            .machine
            .read(registry::MACHINE, registry::MAX_SEQ)
            .unwrap();
        let highest = Order::from_bytes(value.unwrap().as_bytes().unwrap());
        let expected = if std::ptr::eq(pc, &wanted) { OLD } else { NEW };
        assert_eq!(highest, Some(order(expected)));
        pc.machine
            .delete(registry::MACHINE, registry::MAX_SEQ)
            .unwrap();
    }
    assert_same(&pc, &wanted);
}

#[test]
fn a_release_from_before_a_stolen_key_is_not_installed() {
    let pc = running(OLD);
    let stolen = Order { epoch: 2, seq: 1 };
    upgrade::raise_order(&pc.machine, stolen).unwrap();
    pc.manners.borrow_mut().answer = true;
    assert_eq!(install(&pc, NEW), Err(Failed::Undone(Problem::OldEpoch)));
    assert_eq!(install(&pc, OLD), Err(Failed::Undone(Problem::OldEpoch)));
    assert_eq!(upgrade::installed(&pc.machine), Ok(Some(version(OLD))));
}

#[test]
fn nothing_is_closed_in_silent_mode_but_the_installed_app() {
    for other in [App::Portable, App::PerUser, App::Unreachable] {
        let pc = running(OLD);
        pc.manners.borrow_mut().silent = true;
        pc.rest.borrow_mut().app = Some(other.clone());
        let failed = upgrade(&pc, &Package::new(NEW)).unwrap_err();
        assert_eq!(failed, Failed::Undone(Problem::OtherCopy));
        // A script has to know this case.
        assert_eq!(failed.problem().exit_code(), exit::IN_USE);
        assert_eq!(pc.rest.borrow().app, Some(other.clone()));
        assert_same(&pc, &running(OLD));

        let pc = FakePc::new();
        pc.manners.borrow_mut().silent = true;
        pc.rest.borrow_mut().app = Some(other.clone());
        assert_eq!(install(&pc, NEW), Ok(Done::Installed));
        assert_eq!(install::start(&pc, &version(NEW)), Ok(false));
        assert_eq!(pc.rest.borrow().app, Some(other));
    }
}

#[test]
fn a_silent_upgrade_leaves_the_window_as_it_was() {
    for app in [None, Some(App::Installed(version(OLD)))] {
        let pc = running(OLD);
        let was_there = app.is_some();
        pc.close_app().unwrap();
        if was_there {
            pc.start_app(&version(OLD)).unwrap();
        }
        pc.manners.borrow_mut().silent = true;
        assert_eq!(upgrade(&pc, &Package::new(NEW)), Ok(()));
        let now = was_there.then(|| App::Installed(version(NEW)));
        assert_eq!(pc.rest.borrow().app, now);
    }
}

#[test]
fn the_new_app_takes_the_place_of_a_per_user_copy() {
    let pc = FakePc::new();
    pc.rest.borrow_mut().app = Some(App::PerUser);
    install(&pc, NEW).unwrap();
    assert_eq!(install::start(&pc, &version(NEW)), Ok(true));
    assert_eq!(pc.rest.borrow().app, Some(App::Installed(version(NEW))));
    // The page has said so before. Only for a portable copy there is a question.
    assert!(pc.asked.borrow().is_empty());

    let pc = FakePc::new();
    pc.rest.borrow_mut().app = Some(App::Portable);
    install(&pc, NEW).unwrap();
    assert_eq!(install::start(&pc, &version(NEW)), Ok(false));
    assert_eq!(*pc.asked.borrow(), ["OtherCopy"]);
}

#[test]
fn without_a_signed_in_user_only_a_first_install_works() {
    let pc = running(OLD);
    pc.manners.borrow_mut().has_shell = false;
    pc.close_app().unwrap();
    let failed = upgrade(&pc, &Package::new(NEW)).unwrap_err();
    assert!(
        matches!(failed, Failed::Undone(Problem::NoUser(_))),
        "{failed}"
    );
    assert_same(&pc, &running(OLD));

    let pc = FakePc::new();
    pc.manners.borrow_mut().has_shell = false;
    assert_eq!(install(&pc, NEW), Ok(Done::Installed));
}

#[test]
fn an_app_that_does_not_close_is_not_killed() {
    for returns in [false, true] {
        let pc = running(OLD);
        pc.manners.borrow_mut().app_stays = !returns;
        pc.manners.borrow_mut().app_returns = returns;
        let result = upgrade(&pc, &Package::new(NEW));
        assert_undone(&pc, result, &Problem::AppStays);
    }
}

#[test]
fn whoever_reads_the_launcher_can_only_delay_setup() {
    let launcher = stable(file::LAUNCHER);
    let pc = running(OLD);
    pc.files.hold(&launcher, Duration::from_secs(12));
    assert_eq!(upgrade(&pc, &Package::new(NEW)), Ok(()));
    assert_same(&pc, &running(NEW));

    let pc = running(OLD);
    pc.files.hold(&launcher, Duration::from_secs(1000));
    let result = upgrade(&pc, &Package::new(NEW));
    let reason = Problem::HeldOpen(launcher.clone(), vec!["reader.exe".to_owned()]);
    assert_undone(&pc, result, &reason);
}

#[test]
fn the_way_back_goes_on_when_the_launcher_is_free_again() {
    let pc = running(OLD);
    let launcher = stable(file::LAUNCHER);
    // The new app does not work, and somebody reads the new launcher meanwhile.
    let blind = Package::new(NEW).with_fault(file::APP, "blind");
    pc.files.hold_next(&launcher, Duration::from_secs(1000));
    let failed = upgrade(&pc, &blind).unwrap_err();
    assert!(
        matches!(failed, Failed::Stuck(Problem::NotProven(_), _)),
        "{failed}"
    );
    // Even now Windows starts a launcher that works.
    pc.check_promises();

    let next = pc.after_restart();
    repair::run(&next).unwrap();
    assert_same(&next, &running(OLD));
}

#[test]
fn programs_go_on_with_the_files_that_they_have() {
    let pc = running(OLD);
    for path in [stable(file::LAUNCHER), stable(file::CLI)] {
        pc.files.start(&path);
    }
    let cli = pc.files.start(&pc.path(&version(OLD), file::CLI));
    assert_eq!(upgrade(&pc, &Package::new(NEW)), Ok(()));
    // Nobody has taken the files from the old `tl.exe` that still runs.
    assert!(files::check_version(&pc, &version(OLD)).is_ok());
    pc.files.end_file(Some(cli));

    let next = pc.after_crash();
    repair::run(&next).unwrap();
    assert_same(&next, &running(NEW));
}

#[test]
fn a_new_install_before_the_restart_keeps_its_files() {
    let pc = running(OLD);
    pc.files.start(&stable(file::LAUNCHER));
    pc.files.start(&pc.path(&version(OLD), file::CLI));
    let removed = uninstall::run(&pc);
    let expected = Removed {
        data_stays: false,
        later: true,
    };
    assert_eq!(removed, Ok(expected));
    assert!(!pc.rest.borrow().user_data);

    // What is still in use goes at the next start of Windows, and only that.
    let next = pc.after_crash();
    install(&next, OLD).unwrap();
    let wanted = FakePc::new();
    install(&wanted, OLD).unwrap();
    assert_same(&next, &wanted);
}

#[test]
fn uninstalling_removes_only_what_setup_has_written() {
    let pc = running(OLD);
    let foreign = [
        stable(r"app-1.4.0\notes.txt"),
        stable(r"backup of the administrator"),
        stable(r"app-9.9.9"),
    ];
    pc.files.put(&foreign[0], "notes");
    pc.files.put_link(&foreign[1]);
    pc.files.put_link(&foreign[2]);
    // A link in the place of one of our files goes. Where it leads, nothing happens.
    pc.files.put_link(&stable(r"app-1.4.0\tl.exe"));
    uninstall::run(&pc).unwrap();
    let left = pc.files.after_restart();
    let mut expected: Vec<_> = foreign
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    expected.extend(
        [stable(""), stable("app-1.4.0")]
            .map(|path| path.display().to_string().trim_end_matches('\\').to_owned()),
    );
    expected.sort();
    assert_eq!(left.into_keys().collect::<Vec<_>>(), expected);
    assert_eq!(pc.machine.keys(registry::MACHINE), Ok(Vec::new()));
}

#[test]
fn nothing_is_removed_while_windows_still_starts_the_launcher() {
    let pc = running(OLD);
    pc.manners.borrow_mut().replacement_stays = true;
    let failed = uninstall::run(&pc).unwrap_err();
    assert!(matches!(failed, Failed::Undone(_)), "{failed}");
    assert_same(&pc, &running(OLD));
    assert_eq!(Journal::read(&pc.machine), Ok(None));
    // Also if an upgrade was open before.
    let open = Journal {
        operation: Operation::Upgrade,
        step: 9,
        old: Some(version("1.3.2")),
        new: Some(version(OLD)),
    };
    open.save(&pc.machine).unwrap();
    uninstall::run(&pc).unwrap_err();
    assert_eq!(Journal::read(&pc.machine), Ok(Some(open)));
}

#[test]
fn an_uninstall_that_stops_in_the_middle_says_so() {
    let (mut undone, mut unfinished) = (0, 0);
    for change in 1.. {
        let pc = running(OLD);
        pc.fail_at(change);
        let result = uninstall::run(&pc);
        if !pc.has_failed() {
            break;
        }
        match result {
            Err(Failed::Undone(_)) => {
                assert_same(&pc, &running(OLD));
                assert_eq!(Journal::read(&pc.machine), Ok(None));
                undone += 1;
            }
            Err(Failed::Unfinished(_)) => unfinished += 1,
            // Not every failure is an obstacle.
            result => assert!(result.is_ok(), "{result:?}"),
        }
    }
    assert!(undone > 1 && unfinished > 5, "{undone} {unfinished}");
}

#[test]
fn a_setup_that_was_refused_leaves_nothing() {
    let folder = stable("");
    let pc = FakePc::new();
    assert_eq!(pc.kind(&folder), Ok(Kind::Folder));
    uninstall::leave_nothing(&pc).unwrap();
    assert_eq!(pc.kind(&folder), Ok(Kind::Nothing));

    let pc = running(OLD);
    uninstall::leave_nothing(&pc).unwrap();
    assert_same(&pc, &running(OLD));

    // Another setup has to finish this first.
    let pc = FakePc::new();
    let journal = Journal {
        operation: Operation::Install,
        step: 2,
        old: None,
        new: Some(version(OLD)),
    };
    journal.save(&pc.machine).unwrap();
    uninstall::leave_nothing(&pc).unwrap();
    assert_eq!(pc.kind(&folder), Ok(Kind::Folder));
}

#[test]
fn the_data_of_the_user_stays_if_nobody_can_ask_him() {
    let pc = running(OLD);
    pc.manners.borrow_mut().has_shell = false;
    let removed = uninstall::run(&pc).unwrap();
    assert!(removed.data_stays && pc.rest.borrow().user_data);
    // An app that does not close or comes back is no reason to keep everything else.
    for returns in [false, true] {
        let pc = running(OLD);
        pc.manners.borrow_mut().app_stays = !returns;
        pc.manners.borrow_mut().app_returns = returns;
        let removed = uninstall::run(&pc).unwrap();
        assert!(removed.data_stays && removed.later);
    }
}

#[test]
fn a_journal_of_a_newer_setup_stops_everything() {
    let pc = running(OLD);
    let before = pc.snapshot();
    let text = Value::from_text("2|upgrade|5|1.4.0|2.0.0|more");
    pc.machine
        .write(registry::SETUP, registry::JOURNAL, &text)
        .unwrap();
    let unknown = Problem::UnknownJournal(Some(version(NEW)));
    assert_eq!(install(&pc, OLD), Err(Failed::Undone(unknown.clone())));
    assert_eq!(repair::run(&pc), Err(Failed::Undone(unknown.clone())));
    assert_eq!(uninstall::run(&pc), Err(Failed::Undone(unknown)));
    pc.machine
        .delete(registry::SETUP, registry::JOURNAL)
        .unwrap();
    assert!(pc.snapshot() == before);
}

#[test]
fn a_setup_program_registers_only_what_the_journal_names() {
    let pc = running(OLD);
    let register = |text| register::run(&pc, &version(text), order(text));
    assert_eq!(register(OLD), Err(Problem::NotAsked));
    let journal = |operation, step| Journal {
        operation,
        step,
        old: Some(version(OLD)),
        new: Some(version(NEW)),
    };
    let before = pc.snapshot();
    journal(Operation::Undo, 4).save(&pc.machine).unwrap();
    // This is the part of the other one.
    assert_eq!(register(NEW), Err(Problem::NotAsked));
    assert_eq!(register(OLD), Ok(()));
    for (operation, step) in [
        (Operation::Upgrade, 4),
        (Operation::Undo, 6),
        (Operation::Uninstall, 4),
    ] {
        journal(operation, step).save(&pc.machine).unwrap();
        assert_eq!(
            register(OLD),
            Err(Problem::NotAsked),
            "{operation:?} {step}"
        );
    }
    Journal::clear(&pc.machine).unwrap();
    assert!(pc.snapshot() == before);
}

#[test]
fn a_repair_says_what_only_a_new_install_can_heal() {
    let pc = running(OLD);
    let service = pc.path(&version(OLD), file::SERVICE);
    pc.files.delete(&service);
    assert_eq!(
        repair::run(&pc),
        Err(Failed::Undone(Problem::Damaged(service)))
    );
    assert_eq!(install(&pc, OLD), Ok(Done::Mended));
    assert_same(&pc, &running(OLD));

    // The launcher is whole but does not run. Then it must not stand in for Task Manager.
    let blocked = Package::new(OLD).with_fault(file::LAUNCHER, "blocked");
    let pc = FakePc::with(OLD, &blocked);
    repair::run(&pc).unwrap();
    assert!(!pc.rest.borrow().replacement);
}

#[test]
fn the_answer_about_new_versions_is_written_once() {
    let read = |pc: &FakePc| {
        pc.machine
            .number(registry::UNINSTALL, "UpdateCheck")
            .unwrap()
    };
    let run = |pc: &FakePc, text: &str, answer| {
        let package = Package::new(text);
        install::run(pc, &version(text), &package.files(), order(text), answer).unwrap();
    };
    // Nobody was asked, so the app asks.
    let pc = FakePc::new();
    run(&pc, OLD, None);
    assert_eq!(read(&pc), None);

    let pc = FakePc::new();
    run(&pc, OLD, Some(false));
    for (text, answer) in [(OLD, Some(true)), (NEW, None), (NEW, Some(true))] {
        run(&pc, text, answer);
        assert_eq!(read(&pc), Some(0));
    }
}
