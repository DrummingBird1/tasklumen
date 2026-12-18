//! For tests only: a registry that is none, a key that goes by itself, a second process, and the
//! gate before everything that changes a PC.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use super::error::{Result, WinError};
use super::random;
use super::registry::{Hive, Lasting, MAX_VALUE, Registry, Value};
use super::token::Token;
use super::wide::Wide;
use crate::hex;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PROCESS_ABORTED};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};

/// The first line of every test that changes something outside a folder of its own: a service, the
/// registry of the PC, a scheduled task, Program Files. Such a test is also marked
/// `#[ignore = "changes the PC"]`. It runs on a disposable machine and nowhere else, and it fails
/// instead of passing without having tested anything.
pub fn only_on_a_disposable_machine() {
    for (name, value) in [("GITHUB_ACTIONS", "true"), ("TASKLUMEN_MACHINE_TESTS", "1")] {
        let is_set = std::env::var_os(name).is_some_and(|found| found == value);
        assert!(
            is_set,
            "this test changes the PC, and {name} is not {value}"
        );
    }
    let facts = Token::of_this_process().and_then(|token| token.facts());
    assert!(
        facts.unwrap().elevated,
        "this test needs administrator rights"
    );
}

const CHILD: &str = "TASKLUMEN_TEST_CHILD";

/// For a test that ends its process or changes it for good. It calls this first, with its own full
/// name, and gets the end of a second process in which only this test runs. There the result is
/// `None`, and the test does what it wants to try.
pub fn child(test: &str) -> Option<ExitStatus> {
    if std::env::var_os(CHILD).is_some_and(|name| name == test) {
        // Windows shall not report the end that the test is about.
        // SAFETY: the call has no conditions.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        return None;
    }
    let end = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--include-ignored", "--test-threads=1"])
        .env(CHILD, test)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    // Shown only if the test fails.
    print!("{}", String::from_utf8_lossy(&end.stdout));
    Some(end.status)
}

/// `HKEY_CURRENT_USER\Software\TasklumenTest-<random>`, real and empty. It goes with this value.
pub struct TestHive {
    hive: Hive,
    path: String,
}

impl TestHive {
    #[allow(clippy::new_without_default, reason = "it creates something")]
    pub fn new() -> Self {
        let name = hex::encode(&random::bytes::<8>().unwrap());
        let path = format!(r"Software\TasklumenTest-{name}\");
        let hive = Hive::current_user().below(&path);
        hive.create_key("", Lasting::Always).unwrap();
        Self { hive, path }
    }

    /// Below the settings of the user, with a backslash at the end.
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl Deref for TestHive {
    type Target = Hive;

    fn deref(&self) -> &Hive {
        &self.hive
    }
}

impl Drop for TestHive {
    fn drop(&mut self) {
        let path = Wide::new(self.path.trim_end_matches('\\')).unwrap();
        // SAFETY: the path ends with a 0. It leads to the key that `new` has created.
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.pcwstr()) };
    }
}

/// A registry in memory. It can also stop in the middle, as a PC does when the power goes.
pub struct FakeRegistry(Mutex<State>);

#[derive(Clone, Default)]
struct State {
    keys: Keys,
    /// Every state since the last `flush`, the present one included.
    unsaved: Vec<Keys>,
    /// How many changes are still possible.
    left: Option<usize>,
}

/// By path and name in lower case.
type Keys = BTreeMap<String, FakeKey>;

#[derive(Clone, PartialEq)]
struct FakeKey {
    /// The last part of the path, as it was written.
    name: String,
    lasting: Lasting,
    values: BTreeMap<String, (String, Value)>,
}

impl Default for FakeRegistry {
    fn default() -> Self {
        Self::of(Keys::new())
    }
}

impl FakeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn of(keys: Keys) -> Self {
        Self(Mutex::new(State {
            unsaved: vec![keys.clone()],
            keys,
            left: None,
        }))
    }

    /// After this many more changes every call is an error, as if the program had ended there. A
    /// `flush` counts as a change.
    pub fn stop_after(&self, changes: usize) {
        self.state().left = Some(changes);
    }

    /// Everything that can be there after the power went at this moment: what was saved with
    /// `flush`, and each later state, because Windows also saves by itself. Keys that last until
    /// the restart are gone.
    pub fn after_power_cut(&self) -> Vec<Self> {
        let mut possible = self.state().unsaved.clone();
        for keys in &mut possible {
            keys.retain(|_, key| key.lasting == Lasting::Always);
        }
        possible.dedup();
        possible.into_iter().map(Self::of).collect()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn look<T>(&self, look: impl FnOnce(&Keys) -> T) -> Result<T> {
        let state = self.state();
        if state.left == Some(0) {
            return Err(WinError::new("the end of the test", ERROR_PROCESS_ABORTED));
        }
        Ok(look(&state.keys))
    }

    fn change<T>(&self, change: impl FnOnce(&mut Keys) -> Result<T>) -> Result<T> {
        self.look(|_| ())?;
        let mut state = self.state();
        let result = change(&mut state.keys)?;
        let keys = state.keys.clone();
        state.unsaved.push(keys);
        state.left = state.left.map(|left| left.saturating_sub(1));
        Ok(result)
    }
}

fn lower(text: &str) -> String {
    text.trim_end_matches('\\').to_lowercase()
}

fn missing(what: &'static str) -> WinError {
    WinError::new(what, ERROR_FILE_NOT_FOUND)
}

impl Registry for FakeRegistry {
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>> {
        let found = self.look(|keys| {
            let (_, value) = keys.get(&lower(key))?.values.get(&name.to_lowercase())?;
            Some(value.clone())
        })?;
        match found {
            Some(value) if value.data.len() > MAX_VALUE => {
                Err(WinError::new("read from the registry", ERROR_MORE_DATA))
            }
            found => Ok(found),
        }
    }

    fn write(&self, key: &str, name: &str, value: &Value) -> Result<()> {
        self.change(|keys| {
            let key = keys.get_mut(&lower(key));
            let values = &mut key.ok_or_else(|| missing("write to the registry"))?.values;
            let entry = values.entry(name.to_lowercase());
            entry.or_insert((name.to_owned(), value.clone())).1 = value.clone();
            Ok(())
        })
    }

    fn delete(&self, key: &str, name: &str) -> Result<()> {
        self.change(|keys| {
            if let Some(key) = keys.get_mut(&lower(key)) {
                key.values.remove(&name.to_lowercase());
            }
            Ok(())
        })
    }

    fn create_key(&self, key: &str, lasting: Lasting) -> Result<bool> {
        self.change(|keys| {
            let mut path = String::new();
            let mut is_new = false;
            for name in key.split('\\').filter(|name| !name.is_empty()) {
                path = lower(&format!("{path}\\{name}"));
                let path = path.trim_start_matches('\\').to_owned();
                is_new = !keys.contains_key(&path);
                keys.entry(path).or_insert_with(|| FakeKey {
                    name: name.to_owned(),
                    lasting,
                    values: BTreeMap::new(),
                });
            }
            Ok(is_new)
        })
    }

    fn delete_empty_key(&self, key: &str) -> Result<bool> {
        if !self.keys(key)?.is_empty() || !self.values(key)?.is_empty() {
            return Ok(false);
        }
        self.change(|keys| {
            keys.remove(&lower(key));
            Ok(true)
        })
    }

    fn keys(&self, key: &str) -> Result<Vec<String>> {
        self.look(|keys| {
            let above = format!("{}\\", lower(key));
            keys.iter()
                .filter_map(|(path, key)| {
                    let name = path.strip_prefix(&above)?;
                    (!name.contains('\\')).then(|| key.name.clone())
                })
                .collect()
        })
    }

    fn values(&self, key: &str) -> Result<Vec<String>> {
        self.look(|keys| {
            let values = keys
                .get(&lower(key))
                .into_iter()
                .flat_map(|key| &key.values);
            values.map(|(_, (name, _))| name.clone()).collect()
        })
    }

    fn flush(&self, key: &str) -> Result<()> {
        self.change(|keys| {
            let exists = keys.contains_key(&lower(key));
            exists
                .then_some(())
                .ok_or_else(|| missing("save the registry"))
        })?;
        let mut state = self.state();
        state.unsaved = vec![state.keys.clone()];
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_cut_keeps_the_order() {
        let fake = FakeRegistry::new();
        fake.create_key("k", Lasting::Always).unwrap();
        fake.write("k", "a", &Value::from_number(1)).unwrap();
        fake.flush("k").unwrap();
        fake.write("k", "a", &Value::from_number(2)).unwrap();
        fake.create_key("gone", Lasting::UntilRestart).unwrap();
        fake.write("k", "b", &Value::from_number(3)).unwrap();

        let found: Vec<_> = fake
            .after_power_cut()
            .iter()
            .map(|one| {
                assert_eq!(one.create_key("gone", Lasting::Always), Ok(true));
                (one.number("k", "a").unwrap(), one.number("k", "b").unwrap())
            })
            .collect();
        // Never the last change without the one before it.
        assert_eq!(
            found,
            [(Some(1), None), (Some(2), None), (Some(2), Some(3))]
        );
    }

    #[test]
    fn a_program_that_has_ended_changes_nothing_more() {
        let fake = FakeRegistry::new();
        fake.create_key("k", Lasting::Always).unwrap();
        fake.stop_after(1);
        fake.write("k", "a", &Value::from_number(1)).unwrap();
        assert!(fake.write("k", "b", &Value::from_number(1)).is_err());
        assert!(fake.read("k", "a").is_err());
        let after = fake.after_power_cut().pop().unwrap();
        assert_eq!(after.number("k", "a"), Ok(Some(1)));
        assert_eq!(after.number("k", "b"), Ok(None));
    }

    #[test]
    fn a_test_that_changes_the_pc_does_not_run_here() {
        // On a machine where it may run, this test has nothing to say.
        if std::env::var_os("TASKLUMEN_MACHINE_TESTS").is_none() {
            assert!(std::panic::catch_unwind(only_on_a_disposable_machine).is_err());
        }
    }
}
