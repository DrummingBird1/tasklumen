//! Switches a program that starts for every user on or off, the way Windows does it itself.
//!
//! The entry stays where it is. Beside it, Windows keeps a value that says whether it counts. So
//! Windows Task Manager and the Settings show the same, and can change it back.

use super::failure;
use crate::os::Failure;
use std::ffi::OsStr;
use tasklumen_ipc::msg::{Refusal, StartupSource};
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};

/// A flag in the first byte.
const DISABLED: u8 = 1;
/// The first bytes of a new value. Windows writes the same.
const NEW: [u8; 4] = [2, 0, 0, 0];
/// From 1601, where the clock of Windows begins, to 1970.
const SECONDS_TO_1970: i64 = 11_644_473_600;

/// Below `HKEY_LOCAL_MACHINE`, in the 64-bit view, also for the programs of the 32-bit one.
fn key(source: StartupSource) -> &'static str {
    match source {
        StartupSource::Run64 => {
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
        }
        StartupSource::Run32 => {
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32"
        }
        StartupSource::CommonFolder => {
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder"
        }
    }
}

/// `unix_now`: in seconds. Windows remembers since when an entry has been off.
pub(super) fn set(
    machine: &impl Registry,
    source: StartupSource,
    name: &OsStr,
    enabled: bool,
    unix_now: i64,
) -> Result<(), Failure> {
    let unknown = Failure::Refused(Refusal::CheckFailed);
    let name = name.to_str().ok_or(unknown)?;
    let key = key(source);
    let (head, is_new) = match machine.read(key, name).map_err(failure)? {
        // Something that we do not understand is not changed.
        Some(value) => {
            let bytes = value.as_bytes().ok_or(unknown)?;
            let bytes: [u8; 12] = bytes.try_into().map_err(|_| unknown)?;
            let [head @ .., _, _, _, _, _, _, _, _] = bytes;
            (head, false)
        }
        None => (NEW, true),
    };
    let [flags, rest @ ..] = head;
    if enabled == (flags & DISABLED == 0) {
        return Ok(());
    }
    let since = if enabled {
        0
    } else {
        let seconds = unix_now.saturating_add(SECONDS_TO_1970);
        u64::try_from(seconds)
            .unwrap_or(0)
            .saturating_mul(10_000_000)
    };
    let mut bytes = vec![flags ^ DISABLED];
    bytes.extend(rest);
    bytes.extend(since.to_le_bytes());
    if is_new {
        machine.create_key(key, Lasting::Always).map_err(failure)?;
    }
    machine
        .write(key, name, &Value::from_bytes(&bytes))
        .map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::testing::{FakeRegistry, TestHive};

    /// The first moment of 2026, and the same in the time of Windows.
    const NOW: i64 = 1_767_225_600;
    const THEN: [u8; 8] = 134_116_992_000_000_000_u64.to_le_bytes();
    const NAME: &str = "Some program";

    fn value(head: [u8; 4], since: [u8; 8]) -> Option<Value> {
        Some(Value::from_bytes(&[&head[..], &since].concat()))
    }

    fn toggle(registry: &impl Registry) {
        let source = StartupSource::Run32;
        let set = |enabled| set(registry, source, NAME.as_ref(), enabled, NOW);
        let read = || registry.read(key(source), NAME).unwrap();
        // Nobody has ever switched it off, so there is nothing to write.
        assert_eq!(set(true), Ok(()));
        assert_eq!(read(), None);

        assert_eq!(set(false), Ok(()));
        assert_eq!(read(), value([3, 0, 0, 0], THEN));
        assert_eq!(set(true), Ok(()));
        assert_eq!(read(), value([2, 0, 0, 0], [0; 8]));
        // The other lists are as they were.
        let other = registry.read(key(StartupSource::Run64), NAME);
        assert_eq!(other.unwrap(), None);
    }

    #[test]
    fn an_entry_goes_off_and_on_again() {
        toggle(&FakeRegistry::new());
        toggle(&*TestHive::new());
    }

    #[test]
    fn what_windows_has_written_is_kept() {
        let registry = FakeRegistry::new();
        let source = StartupSource::CommonFolder;
        let key = key(source);
        registry.create_key(key, Lasting::Always).unwrap();
        let write = |value: &Value| registry.write(key, NAME, value).unwrap();
        let set = |enabled| set(&registry, source, NAME.as_ref(), enabled, NOW);

        // Off since some other day, and it stays off since that day.
        let old = value([7, 0, 9, 0], [5; 8]).unwrap();
        write(&old);
        assert_eq!(set(false), Ok(()));
        assert_eq!(registry.read(key, NAME).unwrap(), Some(old));
        assert_eq!(set(true), Ok(()));
        let on = value([6, 0, 9, 0], [0; 8]);
        assert_eq!(registry.read(key, NAME).unwrap(), on);

        for foreign in [
            Value::from_bytes(&[2; 11]),
            Value::from_bytes(&[]),
            Value::from_text("aaaaa"),
        ] {
            write(&foreign);
            let refused = Failure::Refused(Refusal::CheckFailed);
            assert_eq!(set(false), Err(refused));
            assert_eq!(registry.read(key, NAME).unwrap(), Some(foreign));
        }
    }
}
