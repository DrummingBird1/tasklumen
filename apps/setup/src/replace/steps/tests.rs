mod interrupted;

use super::fake::{FakePc, Files, Moment};
use super::*;
use std::collections::BTreeMap;
use std::fs;
use tasklumen_ipc::names::registry;
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::testing::{FakeRegistry, TestHive};
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::System::Registry::REG_EXPAND_SZ;

/// What other programs have written into the key before us. `None`: there is no key.
type Original = Option<Vec<(&'static str, Value)>>;

fn originals(files: &Files) -> Vec<Original> {
    let mut variable = Value::from_text(r"%TOOLS%\my tools\procexp64.exe /e");
    variable.kind = REG_EXPAND_SZ.0;
    // Without a 0 at the end.
    let mut odd = Value::from_text(files.tool().to_str().unwrap());
    odd.data.truncate(odd.data.len() - 2);
    let other_option = ("MitigationOptions", Value::from_bytes(&[1; 24]));
    vec![
        None,
        Some(vec![]),
        Some(vec![other_option.clone()]),
        Some(vec![(DEBUGGER, tool(files)), other_option]),
        Some(vec![(DEBUGGER, variable)]),
        Some(vec![(DEBUGGER, odd)]),
        // Windows does not care about these two.
        Some(vec![(DEBUGGER, Value::from_text(""))]),
        Some(vec![(DEBUGGER, Value::from_number(5))]),
    ]
}

fn tool(files: &Files) -> Value {
    Value::from_text(&format!("\"{}\"", files.tool().display()))
}

fn other_tool(files: &Files) -> Value {
    Value::from_text(&format!("\"{}\" -x", files.other().display()))
}

/// Tasklumen is installed there, and another program has options of its own.
fn pc<'a, R: Registry>(files: &'a Files, machine: R, original: &Original) -> FakePc<'a, R> {
    let pc = FakePc::new(files, machine);
    pc.install_it();
    let notepad = TASK_MANAGER_OPTIONS.replace("taskmgr", "notepad");
    pc.write(&notepad, DEBUGGER, &Value::from_text("x.exe"));
    if let Some(values) = original {
        let key = TASK_MANAGER_OPTIONS;
        pc.machine.create_key(key, Lasting::Always).unwrap();
        for (name, value) in values {
            pc.write(key, name, value);
        }
    }
    pc
}

fn fake<'a>(files: &'a Files, original: &Original) -> FakePc<'a, FakeRegistry> {
    pc(files, FakeRegistry::new(), original)
}

/// The user agrees to give up the tool that is there now.
fn agreed<R: Registry>(pc: &FakePc<R>) -> Option<[u8; 32]> {
    pc.debugger().map(|value| fingerprint(&value).unwrap())
}

fn assert_is_on<R: Registry>(pc: &FakePc<R>) {
    assert_eq!(State::read(&pc.machine), Ok(State::On));
    assert_eq!(pc.debugger(), Some(ours(pc.install())));
    assert_eq!(pc.what_starts(), Ok(Started::Launcher));
    let hash = pc.files.hash_of_the_launcher();
    assert_eq!(pc.guard_accepts(), Some(hash.to_vec()));
}

fn assert_is_as_before<R: Registry>(pc: &FakePc<R>, before: &BTreeMap<String, Option<Value>>) {
    let now = pc.everything();
    let paths = before.keys().chain(now.keys());
    let differs: Vec<_> = paths
        .filter(|path| before.get(*path) != now.get(*path))
        .collect();
    assert!(differs.is_empty(), "{differs:?}");
}

fn assert_is_off<R: Registry>(pc: &FakePc<R>, before: &BTreeMap<String, Option<Value>>) {
    assert_is_as_before(pc, before);
    assert_eq!(State::read(&pc.machine), Ok(State::Off));
    let notes = pc.machine.values(REPLACEMENT).unwrap();
    assert!(notes.iter().all(|name| name == STATE), "{notes:?}");
}

#[test]
fn turning_it_off_gives_back_exactly_what_was_there() {
    fn there_and_back<R: Registry>(pc: &FakePc<R>) {
        let before = pc.everything();
        let expected = pc.debugger().map_or(Now::TaskManager, Now::Previous);
        assert_eq!(on(pc, agreed(pc)), Ok(()));
        assert_is_on(pc);
        // Once more, as if the user wanted to repair it. He does not have to agree again.
        assert_eq!(on(pc, None), Ok(()));
        assert_is_on(pc);
        assert_eq!(undo_unfinished(pc), Ok(None));
        assert_is_on(pc);

        assert_eq!(off(pc), Ok(expected));
        assert_is_off(pc, &before);
        // There is nothing left to do. The tool of somebody else is none of our business now.
        let expected = pc.debugger().map_or(Now::TaskManager, Now::OtherTool);
        assert_eq!(off(pc), Ok(expected));
        assert_is_off(pc, &before);
    }
    let files = Files::new();
    for original in originals(&files) {
        there_and_back(&fake(&files, &original));
        let hive = TestHive::new();
        let real: Hive = (*hive).clone();
        there_and_back(&pc(&files, real, &original));
    }
}

#[test]
fn nothing_changes_if_it_cannot_work() {
    type Pc<'a> = FakePc<'a, FakeRegistry>;
    type Break = fn(&Pc);
    let blocked = WinError::new("run the launcher", ERROR_ACCESS_DENIED);
    let cases: [(Break, Reason); 11] = [
        (
            |pc| fs::remove_file(pc.install().launcher()).unwrap(),
            Reason::NotInstalled,
        ),
        (
            |pc| {
                fs::remove_file(pc.install().launcher()).unwrap();
                fs::create_dir(pc.install().launcher()).unwrap();
            },
            Reason::NotInstalled,
        ),
        (
            |pc| {
                let other = Value::from_text(r"C:\Tasklumen");
                pc.write(registry::MACHINE, registry::INSTALL_DIR, &other);
            },
            Reason::NotInstalled,
        ),
        (
            |pc| {
                let version = Value::from_text("1.0.1");
                pc.write(registry::MACHINE, registry::CURRENT_VERSION, &version);
            },
            Reason::NotInstalled,
        ),
        (
            |pc| {
                let journal = Value::from_text("1|upgrade|5|1.0.0|1.0.1");
                pc.write(registry::SETUP, registry::JOURNAL, &journal);
            },
            Reason::UnfinishedSetup,
        ),
        (
            |pc| {
                let (key, name) = (registry::POLICIES, registry::DISABLE_TASK_MANAGER);
                pc.user.create_key(key, Lasting::Always).unwrap();
                pc.user.write(key, name, &Value::from_number(1)).unwrap();
            },
            Reason::Obstacle(Obstacle::Policy),
        ),
        (
            |pc| {
                pc.write(
                    TASK_MANAGER_OPTIONS,
                    registry::USE_FILTER,
                    &Value::from_number(1),
                )
            },
            Reason::Obstacle(Obstacle::PathFilter),
        ),
        (
            |pc| {
                let rule = format!(r"{}\a9e18c21", registry::APPLOCKER_EXE);
                pc.machine.create_key(&rule, Lasting::Always).unwrap();
            },
            Reason::Obstacle(Obstacle::AppLocker),
        ),
        (
            |pc| pc.set_debugger(&Value::from_text("x.exe")),
            Reason::Obstacle(Obstacle::OtherTool(Value::from_text("x.exe"))),
        ),
        (
            |pc| pc.manners.blocked.set(Some(Who::Administrator)),
            Reason::BlockedElevated(blocked),
        ),
        (
            |pc| pc.manners.blocked.set(Some(Who::User)),
            Reason::BlockedForUser(blocked),
        ),
    ];
    for (break_it, reason) in cases {
        let files = Files::new();
        let pc = fake(&files, &None);
        break_it(&pc);
        let before = pc.everything();
        assert_eq!(on(&pc, Some([7; 32])), Err(OnError::Refused(reason)));
        assert_is_off(&pc, &before);
        assert_eq!(pc.machine.values(REPLACEMENT), Ok(Vec::new()));
    }
}

#[test]
fn a_step_that_fails_is_undone() {
    type Break = fn(&FakePc<FakeRegistry>);
    let cases: [(&str, Break); 4] = [
        ("scheduler", |pc| pc.manners.no_scheduler.set(true)),
        ("administrator", |pc| {
            pc.manners.says_no_to.set(Some(Who::Administrator));
        }),
        ("user", |pc| pc.manners.says_no_to.set(Some(Who::User))),
        ("guard", |pc| pc.manners.blind_guard.set(true)),
    ];
    let files = Files::new();
    for original in originals(&files) {
        for (what, break_it) in cases {
            let pc = fake(&files, &original);
            let before = pc.everything();
            break_it(&pc);
            let result = on(&pc, agreed(&pc));
            assert!(
                matches!(result, Err(OnError::Undone(_))),
                "{what}: {result:?}"
            );
            assert_is_off(&pc, &before);
        }
    }
}

#[test]
fn another_tool_that_comes_at_the_same_moment_stays() {
    let files = Files::new();
    let new = other_tool(&files);
    for original in [None, Some(vec![(DEBUGGER, tool(&files))])] {
        for moment in [Moment::Tasks, Moment::LiveTest, Moment::Guard] {
            let pc = fake(&files, &original);
            *pc.manners.another_tool.borrow_mut() = Some((moment, new.clone()));
            let result = on(&pc, agreed(&pc));
            assert!(
                matches!(result, Err(OnError::Undone(_))),
                "{moment:?}: {result:?}"
            );
            let expected = fake(&files, &Some(vec![(DEBUGGER, new.clone())]));
            assert_is_off(&pc, &expected.everything());
        }
    }
}

#[test]
fn a_tool_that_has_taken_our_place_stays() {
    let files = Files::new();
    let before_us = tool(&files);
    let pc = fake(&files, &Some(vec![(DEBUGGER, before_us.clone())]));
    let before = pc.everything();
    on(&pc, agreed(&pc)).unwrap();
    let new = other_tool(&files);
    pc.set_debugger(&new);
    assert_eq!(off(&pc), Ok(Now::OtherTool(new.clone())));
    assert_eq!(pc.debugger(), Some(new));

    // The tool from before us has put itself back.
    pc.set_debugger(&before_us);
    on(&pc, agreed(&pc)).unwrap();
    pc.set_debugger(&before_us);
    assert_eq!(off(&pc), Ok(Now::Previous(before_us)));
    assert_is_off(&pc, &before);
}

#[test]
fn our_value_is_ours_however_it_is_written() {
    let files = Files::new();
    let original = Some(vec![(DEBUGGER, tool(&files))]);
    let mut variable = Value::from_text(r"%ProgramFiles%\Tasklumen\Tasklumen-Launcher.exe /x");
    variable.kind = REG_EXPAND_SZ.0;
    for value in [
        variable,
        Value::from_text(r"D:\TASKLUMEN\tasklumen-launcher.exe"),
    ] {
        let pc = fake(&files, &original);
        let before = pc.everything();
        on(&pc, agreed(&pc)).unwrap();
        pc.set_debugger(&value);
        assert_eq!(off(&pc), Ok(Now::Previous(tool(&files))));
        assert_is_off(&pc, &before);

        // Nobody remembers how it came there. It is not kept as if it were another tool.
        let pc = fake(&files, &Some(vec![(DEBUGGER, value)]));
        assert_eq!(on(&pc, None), Ok(()));
        assert_eq!(off(&pc), Ok(Now::TaskManager));
        assert_eq!(pc.debugger(), None);
    }
}

#[test]
fn a_tool_that_does_not_open_any_more_does_not_come_back() {
    let start = |files: &Files| {
        let original = Some(vec![(DEBUGGER, tool(files))]);
        let machine = FakeRegistry::new();
        let pc = pc(files, machine, &original);
        on(&pc, agreed(&pc)).unwrap();
        pc.machine
    };
    let files = Files::new();
    let gone = Ok(Now::PreviousIsGone(tool(&files)));
    let pc = FakePc::new(&files, start(&files));
    *pc.manners.does_not_run.borrow_mut() = Some(files.tool());
    assert_eq!(off(&pc), gone);
    assert_eq!(pc.what_starts(), Ok(Started::TaskManager));

    // Perhaps it does open, and only we cannot see it.
    let pc = FakePc::new(&files, start(&files));
    pc.manners.starts_nothing.set(true);
    assert_eq!(off(&pc), Ok(Now::Previous(tool(&files))));
    assert_eq!(pc.debugger(), Some(tool(&files)));

    let pc = FakePc::new(&files, start(&files));
    fs::remove_file(files.tool()).unwrap();
    assert_eq!(off(&pc), gone);
    assert_eq!(pc.what_starts(), Ok(Started::TaskManager));
}

#[test]
fn the_repair_after_the_guard_gives_the_tool_back() {
    for with_a_tool in [false, true] {
        let files = Files::new();
        let pc = fake(&files, &with_a_tool.then(|| vec![(DEBUGGER, tool(&files))]));
        let before = pc.everything();
        let expected = pc.debugger().map_or(Now::TaskManager, Now::Previous);
        on(&pc, agreed(&pc)).unwrap();
        fs::remove_file(files.install().launcher()).unwrap();
        assert!(pc.run_guard().is_err());
        assert_eq!(pc.what_starts(), Ok(Started::TaskManager));
        // The note still says that it is on. So the app knows that it has something to offer.
        assert_eq!(State::read(&pc.machine), Ok(State::On));
        assert_eq!(undo_unfinished(&pc), Ok(None));
        assert_eq!(off(&pc), Ok(expected));
        assert_is_off(&pc, &before);
    }
}

#[test]
fn a_program_that_nobody_expects_is_named() {
    let files = Files::new();
    let pc = fake(&files, &None);
    let before = pc.everything();
    *pc.manners.starts_instead.borrow_mut() = Some(files.other());
    let wrong = OffError::WrongProgram(files.other());
    let result = on(&pc, None).unwrap_err();
    assert!(
        matches!(&result, OnError::NotUndone(_, error) if *error == wrong),
        "{result:?}"
    );
    assert_eq!(off(&pc), Err(wrong));
    // Ours is gone, and we still remember what there is to do.
    assert_eq!(pc.debugger(), None);
    assert!(pc.guard_accepts().is_some());
    *pc.manners.starts_instead.borrow_mut() = None;
    assert_eq!(undo_unfinished(&pc), Ok(Some(Now::TaskManager)));
    assert_is_off(&pc, &before);
}

#[test]
fn two_copies_of_the_settings_always_say_the_same() {
    let files = Files::new();
    let in_both = |pc: &FakePc<FakeRegistry>, value: Option<&Value>| {
        for view in pc.views() {
            let found = view.read(TASK_MANAGER_OPTIONS, DEBUGGER).unwrap();
            assert_eq!(found.as_ref(), value);
        }
    };
    for value in [None, Some(tool(&files))] {
        let original = value.clone().map(|value| vec![(DEBUGGER, value)]);
        let mut pc = fake(&files, &original);
        let other = FakeRegistry::new();
        if let Some(value) = &value {
            other
                .create_key(TASK_MANAGER_OPTIONS, Lasting::Always)
                .unwrap();
            other.write(TASK_MANAGER_OPTIONS, DEBUGGER, value).unwrap();
        }
        pc.other_view = Some(other);
        on(&pc, agreed(&pc)).unwrap();
        in_both(&pc, Some(&ours(pc.install())));
        // The power went between the two.
        State::TurningOff.write(&pc.machine).unwrap();
        match &value {
            Some(value) => pc.set_debugger(value),
            None => pc.machine.delete(TASK_MANAGER_OPTIONS, DEBUGGER).unwrap(),
        }
        undo_unfinished(&pc).unwrap();
        in_both(&pc, value.as_ref());
    }
}

#[test]
fn a_damaged_note_leads_back_too() {
    let files = Files::new();
    let original = Some(vec![(DEBUGGER, tool(&files))]);
    let is_back = Now::Previous(tool(&files));
    for state in [Value::from_number(9), Value::from_text("2")] {
        let pc = fake(&files, &original);
        let before = pc.everything();
        on(&pc, agreed(&pc)).unwrap();
        pc.write(REPLACEMENT, STATE, &state);
        assert_eq!(undo_unfinished(&pc), Ok(Some(is_back.clone())));
        assert_is_off(&pc, &before);

        on(&pc, agreed(&pc)).unwrap();
        pc.machine.delete(REPLACEMENT, STATE).unwrap();
        assert_eq!(off(&pc), Ok(is_back.clone()));
        assert_is_off(&pc, &before);
    }
    // Without a backup, or with one that would bring our own launcher back, there is nothing.
    let ours = ours(&files.install());
    for (name, value) in [
        (PREV_KIND, Value::from_number(0)),
        (PREV_TYPE, Value::from_text("1")),
        (PREV_DATA, Value::from_bytes(&ours.data)),
    ] {
        let pc = fake(&files, &original);
        on(&pc, agreed(&pc)).unwrap();
        pc.write(REPLACEMENT, name, &value);
        off(&pc).unwrap();
        assert_eq!(pc.debugger(), None, "{name}");
        assert_eq!(State::read(&pc.machine), Ok(State::Off));
    }
}

#[test]
fn an_upgrade_changes_the_tasks_only_while_it_is_on() {
    let files = Files::new();
    let pc = fake(&files, &None);
    let before = pc.everything();
    assert_eq!(register_tasks(&pc, &[[1; 32]]), Ok(()));
    assert_eq!(check_launcher(&pc), Ok(()));
    assert_is_off(&pc, &before);

    on(&pc, None).unwrap();
    let hashes = [files.hash_of_the_launcher(), [1; 32]];
    assert_eq!(register_tasks(&pc, &hashes), Ok(()));
    assert_eq!(pc.guard_accepts(), Some(hashes.concat()));
    assert_eq!(check_launcher(&pc), Ok(()));

    for who in [Who::Administrator, Who::User] {
        pc.manners.blocked.set(Some(who));
        assert!(check_launcher(&pc).is_err());
        pc.manners.blocked.set(None);
        pc.manners.says_no_to.set(Some(who));
        assert!(check_launcher(&pc).is_err());
        pc.manners.says_no_to.set(None);
    }
    // The guard has seen a launcher that it does not know. That is no reason to go back to it.
    register_tasks(&pc, &[[1; 32]]).unwrap();
    assert!(pc.run_guard().is_err());
    assert_eq!(check_launcher(&pc), Ok(()));
    // The note still says that it is on.
    assert_eq!(register_tasks(&pc, &hashes), Ok(()));
    assert_eq!(pc.guard_accepts(), Some(hashes.concat()));
    off(&pc).unwrap();
    assert_is_off(&pc, &before);
}
