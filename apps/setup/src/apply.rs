//! What becomes of a package that the app has downloaded.
//!
//! The app has checked it already, but any program of the user could have started us with another
//! one. So everything is checked again, with the keys in this program and with values that only an
//! administrator can change. The setup program inside the package has no say in it.

use crate::install::ask_if_older;
use crate::journal::{Journal, number};
use crate::problem::Problem;
use crate::steps::{Change, Failed};
use crate::system::{App, System};
use crate::upgrade;
use std::time::Duration;
use tasklumen_ipc::names::registry;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
use tasklumen_update::UpdateError;
use tasklumen_update::order::{Installed, Offer, Order, judge_downgrade};
use tasklumen_update::package::{Package, Payload};
use tasklumen_update::release::{KeyId, Kind};
use tasklumen_update::verify::{
    SignedRelease, Verified, revoked_from_bytes, revoked_to_bytes, verify,
};

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// How long the old app may take to be there again.
const APP_STARTS: Duration = Duration::from_secs(5);

/// A version that may be installed over the one in use.
#[derive(Debug)]
pub struct Update<'a> {
    old: AppVersion,
    new: AppVersion,
    order: Order,
    files: Payload<'a>,
}

/// Judges a package. `None`: there is nothing to install. `own` is the version of this program.
///
/// With `allow_downgrade` an older version is fine too, if the user says yes once more.
pub fn judge<'a, S: System>(
    system: &S,
    own: &AppVersion,
    package: &'a Package,
    allow_downgrade: bool,
) -> Outcome<Option<Update<'a>>> {
    judge_with(system, own, package, allow_downgrade, verify)
}

fn judge_with<'a, S: System>(
    system: &S,
    own: &AppVersion,
    package: &'a Package,
    allow_downgrade: bool,
    verify: impl FnOnce(&SignedRelease, &[KeyId]) -> Result<Verified, UpdateError>,
) -> Outcome<Option<Update<'a>>> {
    let machine = system.machine();
    if Journal::read(machine)?.is_some() {
        return Err(Problem::UnfinishedSetup);
    }
    // Every way back needs the setup program of the version in use, and that is this one.
    if upgrade::installed(machine)?.as_ref() != Some(own) {
        return Err(Problem::NotInstalled);
    }
    system.undo_unfinished_replacement()?;

    let revoked = revoked_keys(machine)?;
    let release = verify(&package.signed()?, &revoked)?;
    // At once. Whatever else is wrong with this release, the thief of a key must not get another
    // try.
    revoke(machine, revoked, release.revoked_keys())?;

    let highest = upgrade::highest_order(machine)?.ok_or(Problem::UnknownOrder)?;
    let have = Installed {
        version: number(own).ok_or(Problem::NotInstalled)?,
        order: highest.max(Order::THIS_BUILD),
    };
    let offer = if allow_downgrade {
        judge_downgrade(&release, &have)?
    } else {
        tasklumen_update::order::judge(&release, &have, system.unix_now())?
    };
    let order = release.release().order();
    match offer {
        Offer::Install => {}
        Offer::Refresh => {
            upgrade::raise_order(machine, order)?;
            return Ok(None);
        }
        Offer::Nothing => return Ok(None),
    }
    let new = AppVersion::new(&release.release().version.to_string());
    let new = new.map_err(|_| UpdateError::Malformed)?;
    ask_if_older(|question| system.ask(question), own, &new)?;
    Ok(Some(Update {
        old: own.clone(),
        new,
        order,
        files: release.payload(package, Kind::Installed)?,
    }))
}

impl Update<'_> {
    pub fn run<S: System>(&self, system: &S) -> Result<(), Failed> {
        let change = Change::of(Some(self.old.clone()), self.new.clone());
        upgrade::run(system, &change.with(self.files.files(), self.order))
    }
}

/// After an update that was undone: whether the old app is there again. Then it shows why, and
/// setup has nothing to say.
pub fn app_is_back<S: System>(system: &S) -> bool {
    const PAUSE: Duration = Duration::from_millis(250);
    let mut waited = Duration::ZERO;
    loop {
        if matches!(system.app(), Ok(App::Installed(_))) {
            return true;
        }
        if waited >= APP_STARTS {
            return false;
        }
        system.pause(PAUSE);
        waited = waited.saturating_add(PAUSE);
    }
}

/// The keys that an earlier release of the recovery key has declared invalid. If somebody has
/// damaged the list, every key may be on it.
fn revoked_keys(machine: &impl Registry) -> Outcome<Vec<KeyId>> {
    let Some(value) = machine.read(registry::MACHINE, registry::REVOKED_KEYS)? else {
        return Ok(Vec::new());
    };
    let keys = value.as_bytes().and_then(revoked_from_bytes);
    Ok(keys.ok_or(UpdateError::RevokedKey)?)
}

fn revoke(machine: &impl Registry, mut keys: Vec<KeyId>, more: &[KeyId]) -> Outcome {
    let before = keys.len();
    for key in more {
        if !keys.contains(key) {
            keys.push(*key);
        }
    }
    if keys.len() == before {
        return Ok(());
    }
    machine.create_key(registry::MACHINE, Lasting::Always)?;
    let value = Value::from_bytes(&revoked_to_bytes(&keys));
    machine.write(registry::MACHINE, registry::REVOKED_KEYS, &value)?;
    Ok(machine.flush(registry::MACHINE)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakePc, Package as Files, order, version};
    use crate::journal::Operation;
    use tasklumen_release::{Key, draft, pack, sign};
    use tasklumen_update::release::{Release, Target};
    use tasklumen_update::testing::verify_for_test;
    use tasklumen_update::verify::KeyRole;

    const OLD: &str = "1.4.0";
    const NEW: &str = "2.0.0";

    struct Keys {
        release: Key,
        recovery: Key,
    }

    impl Keys {
        fn new() -> Self {
            Self {
                release: Key::new().unwrap(),
                recovery: Key::new().unwrap(),
            }
        }

        /// What the app gives to setup.
        fn apply(
            &self,
            pc: &FakePc,
            package: &Package,
            allow_downgrade: bool,
        ) -> Result<bool, Failed> {
            let keys = [
                (KeyRole::Release, self.release.public()),
                (KeyRole::Recovery, self.recovery.public()),
            ];
            let verify = |release: &SignedRelease, revoked: &[KeyId]| {
                verify_for_test(release, &keys, revoked)
            };
            let own = version(OLD);
            match judge_with(pc, &own, package, allow_downgrade, verify)? {
                Some(update) => update.run(pc).map(|()| true),
                None => Ok(false),
            }
        }
    }

    /// The release of a version with the files of the fake PC.
    fn package(text: &str, at: Order, key: &Key, change: impl FnOnce(&mut Release)) -> Package {
        let files = Files::new(text);
        let files = files.files();
        let files: Vec<_> = files.iter().map(|file| (file.name, file.bytes)).collect();
        let payload = pack(&files).unwrap();
        let payloads = [(Target::THIS, Kind::Installed, &payload[..])];
        let now = FakePc::new().unix_now();
        let mut release = draft(text.parse().unwrap(), at, now, &payloads).unwrap();
        change(&mut release);
        let signed = sign(&release, &[key]).unwrap();
        Package::join(&signed.json, &signed.sig, &payload).unwrap()
    }

    fn running() -> FakePc {
        FakePc::with(OLD, &Files::new(OLD))
    }

    #[test]
    fn a_signed_update_is_installed_and_another_one_is_not() {
        let (keys, stranger) = (Keys::new(), Key::new().unwrap());
        let nothing = |_: &mut Release| {};
        let expired = |release: &mut Release| release.expires = release.published - 1;
        let portable = |release: &mut Release| release.artifacts[0].kind = Kind::Portable;
        let damaged = |release: &mut Release| release.artifacts[0].sha256[0] ^= 1;
        let next = Order { epoch: 2, seq: 1 };
        let far = Order {
            epoch: 1,
            seq: 20_000,
        };
        for (package, reason) in [
            (
                package(NEW, order(NEW), &stranger, nothing),
                UpdateError::UnknownKey,
            ),
            (
                package(NEW, order(NEW), &keys.release, expired),
                UpdateError::Expired,
            ),
            (
                package(NEW, order(NEW), &keys.release, portable),
                UpdateError::WrongTarget,
            ),
            (
                package(NEW, order(NEW), &keys.release, damaged),
                UpdateError::HashMismatch,
            ),
            (
                package(NEW, next, &keys.release, nothing),
                UpdateError::EpochNeedsRecovery,
            ),
            (package(NEW, far, &keys.release, nothing), UpdateError::Jump),
        ] {
            let pc = running();
            let result = keys.apply(&pc, &package, false);
            assert_eq!(result, Err(Problem::Package(reason).into()));
            assert!(pc.snapshot() == running().snapshot(), "{reason}");
        }

        let pc = running();
        let package = package(NEW, order(NEW), &keys.release, nothing);
        assert_eq!(keys.apply(&pc, &package, false), Ok(true));
        let wanted = FakePc::with(NEW, &Files::new(NEW));
        let differences = pc.snapshot().differences(&wanted.snapshot());
        assert!(differences.is_empty(), "{differences}");
    }

    #[test]
    fn only_the_installed_setup_with_an_empty_journal_may_do_it() {
        let keys = Keys::new();
        let package = package(NEW, order(NEW), &keys.release, |_| {});
        let nothing = FakePc::new();
        assert_eq!(
            keys.apply(&nothing, &package, false),
            Err(Problem::NotInstalled.into())
        );
        let other = FakePc::with("1.5.0", &Files::new("1.5.0"));
        assert_eq!(
            keys.apply(&other, &package, false),
            Err(Problem::NotInstalled.into())
        );

        let pc = running();
        let journal = Journal {
            operation: Operation::Upgrade,
            step: 4,
            old: Some(version(OLD)),
            new: Some(version("1.5.0")),
        };
        journal.save(&pc.machine).unwrap();
        assert_eq!(
            keys.apply(&pc, &package, false),
            Err(Problem::UnfinishedSetup.into())
        );
        assert_eq!(Journal::read(&pc.machine), Ok(Some(journal)));
    }

    #[test]
    fn a_stolen_key_is_over_even_if_the_update_fails() {
        let keys = Keys::new();
        let stolen = keys.release.id();
        let next = Order { epoch: 2, seq: 1 };
        let recovery = |change: fn(&mut Release)| {
            package("1.5.0", next, &keys.recovery, |release| {
                release.revoked_keys = vec![stolen];
                change(release);
            })
        };
        let pc = running();
        let damaged = recovery(|release| release.artifacts[0].size += 1);
        let result = keys.apply(&pc, &damaged, false);
        assert_eq!(
            result,
            Err(Problem::Package(UpdateError::SizeMismatch).into())
        );
        assert_eq!(revoked_keys(&pc.machine), Ok(vec![stolen]));

        let by_thief = package(NEW, order(NEW), &keys.release, |_| {});
        let refused = Err(Problem::Package(UpdateError::RevokedKey).into());
        assert_eq!(keys.apply(&pc, &by_thief, false), refused);
        // Twice on the list is not more than once.
        assert_eq!(keys.apply(&pc, &recovery(|_| {}), false), Ok(true));
        assert_eq!(revoked_keys(&pc.machine), Ok(vec![stolen]));
        assert_eq!(upgrade::highest_order(&pc.machine), Ok(Some(next)));

        // Whoever damages the list gets nothing installed.
        let pc = running();
        let value = Value::from_bytes(&[1, 2, 3]);
        pc.machine
            .write(registry::MACHINE, registry::REVOKED_KEYS, &value)
            .unwrap();
        assert_eq!(keys.apply(&pc, &by_thief, false), refused);
    }

    #[test]
    fn without_the_highest_number_nobody_knows_what_is_old() {
        let keys = Keys::new();
        let package = package(NEW, order(NEW), &keys.release, |_| {});
        let pc = running();
        pc.machine
            .delete(registry::MACHINE, registry::MAX_SEQ)
            .unwrap();
        assert_eq!(
            keys.apply(&pc, &package, true),
            Err(Problem::UnknownOrder.into())
        );
        let pc = running();
        let used = Order { epoch: 1, seq: 8 };
        upgrade::raise_order(&pc.machine, used).unwrap();
        assert_eq!(keys.apply(&pc, &package, false), Ok(false));
        assert_eq!(upgrade::installed(&pc.machine), Ok(Some(version(OLD))));
    }

    #[test]
    fn the_same_version_signed_again_changes_one_number() {
        let keys = Keys::new();
        let again = Order { epoch: 1, seq: 9 };
        let pc = running();
        let package = package(OLD, again, &keys.release, |_| {});
        assert_eq!(keys.apply(&pc, &package, false), Ok(false));
        assert_eq!(upgrade::highest_order(&pc.machine), Ok(Some(again)));
        upgrade::raise_order(&pc.machine, Order { epoch: 1, seq: 2 }).unwrap();
        assert_eq!(upgrade::highest_order(&pc.machine), Ok(Some(again)));
    }

    #[test]
    fn an_older_version_needs_the_word_and_a_yes() {
        let keys = Keys::new();
        let older = package("1.3.2", order(OLD), &keys.release, |_| {});
        let pc = running();
        let highest = upgrade::highest_order(&pc.machine);
        assert_eq!(keys.apply(&pc, &older, false), Ok(false));
        let refused = Err(Problem::Older(version(OLD)).into());
        assert_eq!(keys.apply(&pc, &older, true), refused);
        assert!(pc.snapshot() == running().snapshot());

        pc.manners.borrow_mut().answer = true;
        assert_eq!(keys.apply(&pc, &older, true), Ok(true));
        assert_eq!(upgrade::installed(&pc.machine), Ok(Some(version("1.3.2"))));
        // So the newer one is not offered again at once.
        assert_eq!(upgrade::highest_order(&pc.machine), highest);
    }

    #[test]
    fn the_old_app_gets_a_moment_to_come_back() {
        let pc = running();
        assert!(app_is_back(&pc));
        pc.close_app().unwrap();
        assert!(!app_is_back(&pc));
    }
}
