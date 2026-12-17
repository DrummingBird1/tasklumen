//! Which release is newer, and which one may be installed.
//!
//! Releases are ordered by an epoch and a number inside it, not by their versions. A thief who has
//! the release key can use up numbers, but only the recovery key can begin a new epoch, and that
//! beats every number.

use crate::UpdateError;
use crate::verify::{KeyRole, Verified};
use semver::Version;
use std::cmp::Ordering;

/// How far the number of a release may be ahead. One is used for each signed manifest, so this is
/// enough for decades. Without it a single release of a thief could use up all numbers.
const MAX_JUMP: u64 = 10_000;

/// A higher epoch is always newer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Order {
    pub epoch: u32,
    pub seq: u64,
}

impl Order {
    /// The place of the release for which this program was built. Whoever builds a release sets
    /// `TASKLUMEN_EPOCH` and `TASKLUMEN_SEQ` in the environment. Without them, as in a program of
    /// a developer, it is lower than any release.
    pub const THIS_BUILD: Self = Self {
        epoch: number(option_env!("TASKLUMEN_EPOCH"), u32::MAX as u64) as u32,
        seq: number(option_env!("TASKLUMEN_SEQ"), u64::MAX),
    };

    /// For the value [`tasklumen_ipc::names::registry::MAX_SEQ`].
    pub fn to_bytes(self) -> [u8; 12] {
        let number = u128::from(self.epoch) | u128::from(self.seq) << 32;
        let [bytes @ .., _, _, _, _] = number.to_le_bytes();
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (epoch, seq) = bytes.split_first_chunk()?;
        Some(Self {
            epoch: u32::from_le_bytes(*epoch),
            seq: u64::from_le_bytes(seq.try_into().ok()?),
        })
    }
}

#[cfg_attr(
    not(test),
    expect(
        clippy::panic,
        reason = "only the compiler runs it, and for it a panic is an error"
    )
)]
const fn number(text: Option<&str>, max: u64) -> u64 {
    let Some(text) = text else { return 0 };
    match u64::from_str_radix(text, 10) {
        Ok(number) if number <= max => number,
        _ => panic!("TASKLUMEN_EPOCH or TASKLUMEN_SEQ is not a number"),
    }
}

/// The newest manifest that the app has seen. It belongs to the user, so setup never reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub order: Order,
    /// [`Verified::hash`].
    pub hash: [u8; 32],
    /// After this time, in seconds since 1970, the app can no longer say that it is the newest
    /// version. A newer manifest must exist by then, and the app has not got it.
    pub expires: i64,
}

impl Seen {
    pub fn of(release: &Verified) -> Self {
        Self {
            order: release.release().order(),
            hash: release.hash(),
            expires: release.release().expires,
        }
    }

    /// For the file in which the app keeps it.
    pub fn to_bytes(&self) -> Vec<u8> {
        let expires = self.expires.to_le_bytes();
        [&self.order.to_bytes()[..], &self.hash, &expires].concat()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (bytes, expires) = bytes.split_last_chunk()?;
        let (order, hash) = bytes.split_last_chunk()?;
        Some(Self {
            order: Order::from_bytes(order)?,
            hash: *hash,
            expires: i64::from_le_bytes(*expires),
        })
    }
}

/// Whether this manifest is at least as new as the newest one that the app has seen. If not,
/// somebody shows us something old. The same one again is fine, or an update that the user has put
/// off would never be offered again.
pub fn is_fresh(release: &Verified, seen: Option<&Seen>) -> bool {
    let Some(seen) = seen else { return true };
    let order = release.release().order();
    order > seen.order || (order == seen.order && release.hash() == seen.hash)
}

/// What is here already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    /// The higher one of [`Order::THIS_BUILD`] and the value `MaxSeq` in the registry. A per-user
    /// copy has only the first.
    pub order: Order,
}

/// What follows from a manifest that may be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Install,
    /// The same version, signed again. Only its order and its dates are new.
    Refresh,
    Nothing,
}

/// Whether a release may be installed over what is here. `now` is in seconds since 1970.
///
/// [`UpdateError::Expired`] also comes back when there would be nothing to install: somebody may
/// keep the newer releases from us, so the app cannot say that this is the newest version.
pub fn judge(release: &Verified, have: &Installed, now: i64) -> Result<Offer, UpdateError> {
    let offer = match place(release, have)? {
        Ordering::Greater => match release.release().version.cmp_precedence(&have.version) {
            Ordering::Greater => Offer::Install,
            Ordering::Equal => Offer::Refresh,
            Ordering::Less => Offer::Nothing,
        },
        Ordering::Equal | Ordering::Less => Offer::Nothing,
    };
    // An app that does not know the present release key needs the last release of the recovery key
    // first, however old that is.
    let bridge = release.signer() == KeyRole::Recovery && offer == Offer::Install;
    if now > release.release().expires && !bridge {
        return Err(UpdateError::Expired);
    }
    Ok(offer)
}

/// The same when the user wants to go back to an older version and has confirmed it. Then neither
/// the version, a lower number nor the date counts, but the epoch still does.
pub fn judge_downgrade(release: &Verified, have: &Installed) -> Result<Offer, UpdateError> {
    place(release, have)?;
    if release.release().version == have.version {
        return Ok(Offer::Nothing);
    }
    Ok(Offer::Install)
}

/// How the order of a release compares with the one that is here, if it is allowed at all.
fn place(release: &Verified, have: &Installed) -> Result<Ordering, UpdateError> {
    let (new, have) = (release.release().order(), have.order);
    // The numbers start again in a new epoch.
    let before = match new.epoch.cmp(&have.epoch) {
        Ordering::Less => return Err(UpdateError::OldEpoch),
        Ordering::Equal => have.seq,
        Ordering::Greater if release.signer() != KeyRole::Recovery => {
            return Err(UpdateError::EpochNeedsRecovery);
        }
        Ordering::Greater => 0,
    };
    if new.seq.saturating_sub(before) > MAX_JUMP {
        return Err(UpdateError::Jump);
    }
    Ok(new.cmp(&have))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::example::{
        EXPIRES, PUBLISHED, recovery_key, release, release_key, verified,
    };

    const MAX: u64 = u64::MAX;

    fn have(version: &str, epoch: u32, seq: u64) -> Installed {
        Installed {
            version: version.parse().unwrap(),
            order: Order { epoch, seq },
        }
    }

    fn signed(role: KeyRole, version: &str, epoch: u32, seq: u64) -> Verified {
        let key = match role {
            KeyRole::Release => release_key(),
            KeyRole::Recovery => recovery_key(),
        };
        verified(&release(version, epoch, seq), &key)
    }

    #[test]
    fn the_epoch_counts_first() {
        let order = |epoch, seq| Order { epoch, seq };
        assert!(order(2, 1) > order(1, u64::MAX));
        assert!(order(1, 2) > order(1, 1));
        assert!(order(1, 1) > Order::THIS_BUILD || option_env!("TASKLUMEN_SEQ").is_some());
    }

    #[test]
    fn the_order_decides_what_may_be_installed() {
        use KeyRole::{Recovery, Release};
        use UpdateError::{EpochNeedsRecovery, Jump, OldEpoch};
        let have = have("1.4.0", 2, 50);
        for (role, epoch, seq, expected) in [
            (Release, 2, 51, Ok(Offer::Install)),
            (Recovery, 2, 51, Ok(Offer::Install)),
            (Release, 2, 10_050, Ok(Offer::Install)),
            (Release, 2, 10_051, Err(Jump)),
            (Recovery, 2, 10_051, Err(Jump)),
            (Release, 2, MAX, Err(Jump)),
            (Release, 2, 50, Ok(Offer::Nothing)),
            (Release, 2, 49, Ok(Offer::Nothing)),
            (Release, 2, 0, Ok(Offer::Nothing)),
            (Recovery, 3, 1, Ok(Offer::Install)),
            (Recovery, 3, 10_000, Ok(Offer::Install)),
            (Recovery, 3, 10_001, Err(Jump)),
            (Recovery, 9, 1, Ok(Offer::Install)),
            (Release, 3, 1, Err(EpochNeedsRecovery)),
            (Release, 1, 51, Err(OldEpoch)),
            (Recovery, 1, MAX, Err(OldEpoch)),
        ] {
            let release = signed(role, "1.5.0", epoch, seq);
            let offer = judge(&release, &have, PUBLISHED);
            assert_eq!(offer, expected, "{role:?} {epoch}.{seq}");
        }
    }

    #[test]
    fn the_version_decides_what_is_offered() {
        let have = have("1.4.0", 1, 5);
        for (version, expected) in [
            ("1.4.1", Offer::Install),
            ("1.10.0", Offer::Install),
            ("1.4.0", Offer::Refresh),
            ("1.4.0-rc.1", Offer::Nothing),
            ("1.3.9", Offer::Nothing),
        ] {
            let release = signed(KeyRole::Release, version, 1, 6);
            assert_eq!(judge(&release, &have, PUBLISHED), Ok(expected), "{version}");
        }
    }

    /// The thief uses up all numbers that he can, and the recovery key still wins.
    #[test]
    fn a_stolen_key_does_not_stop_us() {
        let mut here = have("1.4.0", 1, 5);
        let all_at_once = signed(KeyRole::Release, "2.0.0", 1, MAX);
        let refused = judge(&all_at_once, &here, PUBLISHED);
        assert_eq!(refused, Err(UpdateError::Jump));
        let some = signed(KeyRole::Release, "9.0.0", 1, 10_005);
        assert_eq!(judge(&some, &here, PUBLISHED), Ok(Offer::Install));
        here = have("9.0.0", 1, 10_005);
        let ours = signed(KeyRole::Recovery, "9.0.1", 2, 1);
        assert_eq!(judge(&ours, &here, PUBLISHED), Ok(Offer::Install));
        here = have("9.0.1", 2, 1);
        let again = signed(KeyRole::Release, "9.9.0", 1, 10_006);
        let refused = judge(&again, &here, PUBLISHED);
        assert_eq!(refused, Err(UpdateError::OldEpoch));
    }

    #[test]
    fn an_old_manifest_proves_nothing() {
        let have = have("1.4.0", 1, 5);
        let ten_years = 10 * 365 * 24 * 60 * 60;
        for (version, seq, in_time) in [
            ("1.5.0", 6, Offer::Install),
            ("1.4.0", 6, Offer::Refresh),
            ("1.4.0", 5, Offer::Nothing),
        ] {
            let release = signed(KeyRole::Release, version, 1, seq);
            // A clock that is slow changes nothing.
            for now in [i64::MIN, PUBLISHED - ten_years, PUBLISHED, EXPIRES] {
                assert_eq!(judge(&release, &have, now), Ok(in_time));
            }
            for now in [EXPIRES + 1, PUBLISHED + ten_years, i64::MAX] {
                assert_eq!(judge(&release, &have, now), Err(UpdateError::Expired));
            }
        }
        // The reason why nobody may install it is more important than its age.
        let old = signed(KeyRole::Release, "1.5.0", 0, 1);
        assert_eq!(judge(&old, &have, i64::MAX), Err(UpdateError::OldEpoch));
    }

    #[test]
    fn a_bridge_to_a_new_key_does_not_expire() {
        let have = have("1.4.0", 1, 5);
        let bridge = signed(KeyRole::Recovery, "1.5.0", 2, 1);
        assert_eq!(judge(&bridge, &have, i64::MAX), Ok(Offer::Install));
        // But it never shows that there is nothing newer.
        let same = signed(KeyRole::Recovery, "1.4.0", 1, 5);
        assert_eq!(judge(&same, &have, i64::MAX), Err(UpdateError::Expired));
    }

    #[test]
    fn the_user_may_go_back_inside_an_epoch() {
        let have = have("1.4.0", 2, 50);
        for (role, version, epoch, seq, expected) in [
            (KeyRole::Release, "1.3.0", 2, 40, Ok(Offer::Install)),
            (KeyRole::Release, "1.3.0", 2, 1, Ok(Offer::Install)),
            (KeyRole::Release, "1.4.0", 2, 50, Ok(Offer::Nothing)),
            (KeyRole::Release, "1.3.0", 1, 40, Err(UpdateError::OldEpoch)),
            (
                KeyRole::Recovery,
                "1.3.0",
                1,
                40,
                Err(UpdateError::OldEpoch),
            ),
            (
                KeyRole::Release,
                "1.3.0",
                3,
                1,
                Err(UpdateError::EpochNeedsRecovery),
            ),
            (KeyRole::Release, "1.3.0", 2, MAX, Err(UpdateError::Jump)),
        ] {
            let release = signed(role, version, epoch, seq);
            let offer = judge_downgrade(&release, &have);
            assert_eq!(offer, expected, "{role:?} {version} {epoch}.{seq}");
        }
    }

    #[test]
    fn something_older_than_before_is_not_fresh() {
        let seen = Seen::of(&signed(KeyRole::Release, "1.4.0", 2, 5));
        for (version, epoch, seq, expected) in [
            // An offer that the user has put off comes again.
            ("1.4.0", 2, 5, true),
            ("1.4.0", 2, 6, true),
            ("1.3.0", 3, 1, true),
            ("1.4.0", 2, 4, false),
            ("1.4.0", 1, 6, false),
            // The same number twice: one of them is not from us.
            ("1.5.0", 2, 5, false),
        ] {
            let release = signed(KeyRole::Recovery, version, epoch, seq);
            let fresh = is_fresh(&release, Some(&seen));
            assert_eq!(fresh, expected, "{version} {epoch}.{seq}");
            assert!(is_fresh(&release, None));
        }
    }

    #[test]
    fn the_registry_keeps_the_order() {
        let order = Order {
            epoch: 0x0403_0201,
            seq: 0x0c0b_0a09_0807_0605,
        };
        let bytes = order.to_bytes();
        assert_eq!(bytes, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(Order::from_bytes(&bytes), Some(order));
        for wrong in [&bytes[..11], &[0; 13], &[]] {
            assert_eq!(Order::from_bytes(wrong), None);
        }
    }

    #[test]
    fn a_number_from_the_environment_is_taken_as_it_is() {
        assert_eq!(number(None, 10), 0);
        assert_eq!(number(Some("10"), 10), 10);
        for wrong in ["", "11", "-1", "1 ", "x"] {
            let result = std::panic::catch_unwind(|| number(Some(wrong), 10));
            assert!(result.is_err(), "{wrong}");
        }
    }
}
