//! The two files of the registry that setup changes. Windows saves each of them on its own.

use super::Clock;
use std::collections::BTreeMap;
use std::rc::Rc;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_ipc::win::testing::FakeRegistry;

pub struct Machine {
    clock: Rc<Clock>,
    software: FakeRegistry,
    system: FakeRegistry,
}

/// Keys of Windows that setup finds.
const SOFTWARE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const SYSTEM: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application";

impl Machine {
    pub fn new(clock: Rc<Clock>) -> Self {
        let hive = |key| {
            let hive = FakeRegistry::new();
            hive.create_key(key, Lasting::Always).unwrap();
            hive.flush(key).unwrap();
            hive
        };
        Self {
            clock,
            software: hive(SOFTWARE),
            system: hive(SYSTEM),
        }
    }

    fn hive(&self, key: &str) -> &FakeRegistry {
        match key.split('\\').next() {
            Some(root) if root.eq_ignore_ascii_case("SOFTWARE") => &self.software,
            Some(root) if root.eq_ignore_ascii_case("SYSTEM") => &self.system,
            _ => panic!("setup has nothing to do in {key}"),
        }
    }

    pub fn with_clock(self, clock: Rc<Clock>) -> Self {
        Self { clock, ..self }
    }

    /// What the service manager does after a change.
    pub fn save_services(&self) -> Result<()> {
        self.flush(SYSTEM)
    }

    pub fn copy(&self) -> Self {
        let now = |hive: &FakeRegistry| hive.after_power_cut().pop().unwrap();
        Self {
            clock: Rc::clone(&self.clock),
            software: now(&self.software),
            system: now(&self.system),
        }
    }

    pub fn after_power_cut(&self) -> Vec<Self> {
        let mut possible = Vec::new();
        for software in self.software.after_power_cut() {
            for system in self.system.after_power_cut() {
                possible.push(Self {
                    clock: Rc::clone(&self.clock),
                    software: software.after_power_cut().pop().unwrap(),
                    system,
                });
            }
        }
        possible
    }

    /// All values by their paths, and the keys too, so that an empty one is seen.
    pub fn everything(&self) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for root in ["SOFTWARE", "SYSTEM"] {
            collect(self.hive(root), root, &mut found);
        }
        found
    }
}

fn collect(hive: &FakeRegistry, key: &str, found: &mut BTreeMap<String, String>) {
    found.insert(key.to_lowercase(), "a key".to_owned());
    for name in hive.values(key).unwrap() {
        let value = hive.read(key, &name).unwrap().unwrap();
        found.insert(
            format!("{}\\{name}", key.to_lowercase()),
            format!("{value:?}"),
        );
    }
    for name in hive.keys(key).unwrap() {
        collect(hive, &format!("{key}\\{name}"), found);
    }
}

impl Registry for Machine {
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>> {
        self.clock.look()?;
        self.hive(key).read(key, name)
    }

    fn write(&self, key: &str, name: &str, value: &Value) -> Result<()> {
        self.clock.change()?;
        self.hive(key).write(key, name, value)
    }

    fn delete(&self, key: &str, name: &str) -> Result<()> {
        self.clock.change()?;
        self.hive(key).delete(key, name)
    }

    fn create_key(&self, key: &str, lasting: Lasting) -> Result<bool> {
        self.clock.change()?;
        self.hive(key).create_key(key, lasting)
    }

    fn delete_empty_key(&self, key: &str) -> Result<bool> {
        self.clock.change()?;
        self.hive(key).delete_empty_key(key)
    }

    fn keys(&self, key: &str) -> Result<Vec<String>> {
        self.clock.look()?;
        self.hive(key).keys(key)
    }

    fn values(&self, key: &str) -> Result<Vec<String>> {
        self.clock.look()?;
        self.hive(key).values(key)
    }

    fn flush(&self, key: &str) -> Result<()> {
        self.clock.change()?;
        self.hive(key).flush(key)?;
        self.clock.saves.set(self.clock.saves.get() + 1);
        Ok(())
    }
}
