//! What is left when one of the two actions stops in the middle.

use super::super::fake::Flaky;
use super::*;

type Action<R> = fn(&FakePc<Flaky<R>>, Option<[u8; 32]>) -> bool;

/// Whether it is on before, and then what happens. The answer is whether it could finish.
fn actions<R: Registry>() -> [(bool, Action<R>); 3] {
    [
        (false, |pc, agreed| on(pc, agreed).is_ok()),
        (true, |pc, agreed| on(pc, agreed).is_ok()),
        (true, |pc, _| off(pc).is_ok()),
    ]
}

/// An action in which something has gone wrong.
struct Stopped<'a, R> {
    pc: FakePc<'a, Flaky<R>>,
    finished: bool,
    before: BTreeMap<String, Option<Value>>,
    opened_before: Started,
}

/// `None`: the action has finished before anything went wrong.
fn stop<'a, R: Registry>(
    files: &'a Files,
    machine: R,
    original: &Original,
    (is_on, action): (bool, Action<R>),
    go_wrong: impl FnOnce(&Flaky<R>),
) -> Option<Stopped<'a, R>> {
    let pc = pc(files, Flaky::new(machine), original);
    let (before, agreed) = (pc.everything(), agreed(&pc));
    let opened_before = pc.what_starts().unwrap();
    if is_on {
        on(&pc, agreed).unwrap();
    }
    pc.machine.flush("SOFTWARE").unwrap();
    go_wrong(&pc.machine);
    let finished = action(&pc, agreed);
    if !pc.machine.stop() {
        assert!(finished);
        return None;
    }
    Some(Stopped {
        pc,
        finished,
        before,
        opened_before,
    })
}

impl<R> Stopped<'_, R> {
    /// Somebody who asks for a task manager gets one, our launcher is never without its guard, and
    /// there is a way back to the beginning.
    fn assert_can_go_back(&self, pc: &FakePc<impl Registry>) {
        let opens = pc.what_starts().unwrap();
        if opens == Started::Launcher {
            let hash = pc.files.hash_of_the_launcher();
            assert_eq!(pc.guard_accepts(), Some(hash.to_vec()));
        } else {
            assert_eq!(opens, self.opened_before);
        }
        undo_unfinished(pc).unwrap();
        if State::read(&pc.machine) == Ok(State::On) {
            assert_is_on(pc);
            off(pc).unwrap();
        }
        // What is left of a backup means nothing now.
        assert_is_as_before(pc, &self.before);
        assert_eq!(State::read(&pc.machine), Ok(State::Off));
    }
}

#[test]
fn after_a_power_cut_at_any_moment_there_is_a_way_back() {
    let files = Files::new();
    let mut cuts = 0;
    for original in originals(&files) {
        for action in actions() {
            for changes in 0.. {
                let end = |machine: &Flaky<_>| machine.end_after(changes);
                let machine = FakeRegistry::new();
                let Some(stopped) = stop(&files, machine, &original, action, end) else {
                    break;
                };
                for machine in stopped.pc.machine.registry.after_power_cut() {
                    stopped.assert_can_go_back(&FakePc::new(&files, machine));
                    cuts += 1;
                }
            }
        }
    }
    assert!(cuts > 1_000, "{cuts}");
}

/// Nobody can cut off the real registry here, but the program can end.
#[test]
fn after_an_end_at_any_moment_there_is_a_way_back_in_the_real_registry() {
    let files = Files::new();
    let mut ends = 0;
    let other_option = ("MitigationOptions", Value::from_bytes(&[1; 24]));
    for original in [None, Some(vec![(DEBUGGER, tool(&files)), other_option])] {
        for action in actions() {
            for changes in 0.. {
                let end = |machine: &Flaky<_>| machine.end_after(changes);
                let hive = TestHive::new();
                let machine: Hive = (*hive).clone();
                let Some(stopped) = stop(&files, machine, &original, action, end) else {
                    break;
                };
                stopped.assert_can_go_back(&stopped.pc);
                ends += 1;
            }
        }
    }
    assert!(ends > 100, "{ends}");
}

#[test]
fn an_error_of_windows_at_any_moment_leaves_a_way_back() {
    let files = Files::new();
    for original in originals(&files) {
        for action in actions() {
            for calls in 0.. {
                let fail = |machine: &Flaky<_>| machine.fail_once_after(calls);
                let machine = FakeRegistry::new();
                let Some(stopped) = stop(&files, machine, &original, action, fail) else {
                    break;
                };
                let pc = &stopped.pc;
                let (is_on, _) = action;
                if !is_on {
                    // That one goes back by itself.
                    assert!(!stopped.finished);
                    assert_is_off(pc, &stopped.before);
                }
                // A task that could not be removed does no harm, and somebody tells the user.
                if State::read(&pc.machine) == Ok(State::Off) {
                    pc.remove_tasks().unwrap();
                }
                stopped.assert_can_go_back(pc);
            }
        }
    }
}
