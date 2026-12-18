//! Whether a release is ours: the keys, the signatures, and the type that only exists afterwards.

use crate::UpdateError;
use crate::package::{Package, Payload};
use crate::release::{self, KeyId, Kind, Release, Target};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use tasklumen_ipc::bounded::BVec;

/// What is signed: this, and then the bytes of `release.json`. So a signature is good for nothing
/// else.
pub const CONTEXT: &[u8] = b"TASKLUMEN-RELEASE-V1\0";

/// The most bytes of `release.json`.
pub const MAX_MANIFEST: usize = 64 * 1024;

/// The second one is the higher role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyRole {
    /// Signs the normal releases.
    Release,
    /// Signs when the release key is lost or stolen. Only it can begin a new epoch and declare
    /// keys invalid.
    Recovery,
}

/// The public keys that this program trusts, from `keys.rs`. While that file has none, no release
/// is accepted.
///
/// A build for tests trusts keys of the tests instead, and has another
/// [`PRODUCT`](crate::release::PRODUCT). They come from `TASKLUMEN_TEST_KEYS` in the environment of
/// the build: first the release key and then the recovery key, each as 64 hex digits, with a blank
/// between them.
pub const KEYS: &[(KeyRole, [u8; 32])] = match (TEST_KEYS, crate::keys::PUBLIC) {
    (None, None) => &[],
    (Some(keys), _) | (None, Some(keys)) => &[
        (KeyRole::Release, key(keys, 0)),
        (KeyRole::Recovery, key(keys, 65)),
    ],
};

pub(crate) const TEST_KEYS: Option<&str> = option_env!("TASKLUMEN_TEST_KEYS");

#[cfg_attr(
    not(test),
    expect(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "only the compiler runs it, and for it a mistake is an error"
    )
)]
const fn key(keys: &str, at: usize) -> [u8; 32] {
    let keys = keys.as_bytes();
    assert!(keys.len() == 129 && keys[64] == b' ', "not two keys");
    let mut key = [0; 32];
    let mut place = 0;
    while place < key.len() {
        key[place] = digit(keys[at + 2 * place]) << 4 | digit(keys[at + 2 * place + 1]);
        place += 1;
    }
    key
}

const fn digit(digit: u8) -> u8 {
    assert!(matches!(digit, b'0'..=b'9' | b'a'..=b'f'), "not hex");
    (digit & 0xf).wrapping_add(if digit > b'9' { 9 } else { 0 })
}

/// How a signature names its key.
pub fn key_id(public: &[u8; 32]) -> KeyId {
    let hash: [u8; 32] = Sha256::digest(public).into();
    let mut id = KeyId::default();
    id.iter_mut().zip(hash).for_each(|(to, from)| *to = from);
    id
}

/// A `release.json` as it came, and its signatures. Nobody has looked at them yet.
#[derive(Clone, Debug)]
pub struct SignedRelease<'a> {
    /// At most [`MAX_MANIFEST`].
    pub bytes: &'a [u8],
    pub sigs: BVec<Sig, 4>,
}

impl<'a> SignedRelease<'a> {
    /// From the two files `release.json` and `release.sig`.
    pub fn new(json: &'a [u8], sig: &[u8]) -> Result<Self, UpdateError> {
        if json.len() > MAX_MANIFEST {
            return Err(UpdateError::TooLarge);
        }
        let (sigs, rest) = sig.as_chunks();
        let sigs: Vec<_> = sigs.iter().map(Sig::from_bytes).collect();
        if sigs.is_empty() || !rest.is_empty() {
            return Err(UpdateError::Malformed);
        }
        Ok(Self {
            bytes: json,
            sigs: sigs.try_into().map_err(|_| UpdateError::Malformed)?,
        })
    }
}

/// One entry of `release.sig`. That file has one to four of them and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sig {
    pub key_id: KeyId,
    pub sig: [u8; 64],
}

impl Sig {
    pub const SIZE: usize = size_of::<KeyId>() + 64;

    fn from_bytes(bytes: &[u8; Self::SIZE]) -> Self {
        let mut entry = Self {
            key_id: KeyId::default(),
            sig: [0; 64],
        };
        let places = entry.key_id.iter_mut().chain(&mut entry.sig);
        places.zip(bytes).for_each(|(to, from)| *to = *from);
        entry
    }

    /// For the tool that makes a release.
    pub fn to_bytes(self) -> Vec<u8> {
        [&self.key_id[..], &self.sig].concat()
    }
}

/// A release whose signature is right. [`verify`] is the only way to get one, so "read, but not
/// checked" does not exist.
#[derive(Clone, Debug)]
pub struct Verified {
    release: Release,
    signer: KeyRole,
    hash: [u8; 32],
}

impl Verified {
    pub fn release(&self) -> &Release {
        &self.release
    }

    /// The highest role among the keys that have signed it.
    pub fn signer(&self) -> KeyRole {
        self.signer
    }

    /// The SHA-256 of `release.json`.
    pub fn hash(&self) -> [u8; 32] {
        self.hash
    }

    /// Whether this is its `release.json`.
    pub fn is_made_from(&self, json: &[u8]) -> bool {
        self.hash[..] == Sha256::digest(json)[..]
    }

    /// The keys that are no longer valid. Empty if the release key has signed this, because a
    /// thief could use that.
    pub fn revoked_keys(&self) -> &[KeyId] {
        match self.signer {
            KeyRole::Release => &[],
            KeyRole::Recovery => &self.release.revoked_keys,
        }
    }

    /// The files in a package, if they are those of this release for this PC. Compares their size
    /// and their SHA-256 first.
    pub fn payload<'a>(
        &self,
        package: &'a Package,
        kind: Kind,
    ) -> Result<Payload<'a>, UpdateError> {
        let artifact = self.release.artifact(Target::THIS, kind);
        let artifact = artifact.ok_or(UpdateError::WrongTarget)?;
        let payload = package.payload()?;
        artifact.check(payload)?;
        Payload::parse(payload)
    }
}

/// Checks the size and a signature of one of [`KEYS`], and reads the release only after that.
/// `revoked` is what an earlier release of the recovery key has declared invalid.
pub fn verify(release: &SignedRelease, revoked: &[KeyId]) -> Result<Verified, UpdateError> {
    verify_with(release, KEYS, revoked)
}

/// For the tool that makes a release: whether an app that trusts `keys` would accept this one. The
/// answer is not a [`Verified`], so nobody can install anything with it.
pub fn is_accepted_with(
    keys: &[(KeyRole, [u8; 32])],
    release: &SignedRelease,
) -> Result<(), UpdateError> {
    verify_with(release, keys, &[]).map(|_| ())
}

pub(crate) fn verify_with(
    release: &SignedRelease,
    keys: &[(KeyRole, [u8; 32])],
    revoked: &[KeyId],
) -> Result<Verified, UpdateError> {
    let signer = signer(release, keys, revoked)?;
    Ok(Verified {
        release: release::parse(release.bytes)?,
        signer,
        hash: Sha256::digest(release.bytes).into(),
    })
}

/// The highest role among the keys that have signed these bytes. A release may have signatures for
/// programs that know other keys than this one, so those do not count. But a wrong signature of a
/// key that we know is never an accident.
fn signer(
    release: &SignedRelease,
    keys: &[(KeyRole, [u8; 32])],
    revoked: &[KeyId],
) -> Result<KeyRole, UpdateError> {
    if keys.is_empty() {
        return Err(UpdateError::NoKeys);
    }
    if release.bytes.len() > MAX_MANIFEST {
        return Err(UpdateError::TooLarge);
    }
    let signed = [CONTEXT, release.bytes].concat();
    let mut signer = None;
    let mut reason = UpdateError::UnknownKey;
    for entry in &release.sigs {
        let Some((role, public)) = keys.iter().find(|(_, key)| key_id(key) == entry.key_id) else {
            continue;
        };
        if revoked.contains(&entry.key_id) {
            reason = UpdateError::RevokedKey;
            continue;
        }
        // The strict form refuses keys with which anybody can sign anything, and a second spelling
        // of the same signature.
        VerifyingKey::from_bytes(public)
            .and_then(|key| key.verify_strict(&signed, &Signature::from_bytes(&entry.sig)))
            .map_err(|_| UpdateError::BadSignature)?;
        signer = signer.max(Some(*role));
    }
    signer.ok_or(reason)
}

/// For the value [`tasklumen_ipc::names::registry::REVOKED_KEYS`].
pub fn revoked_to_bytes(keys: &[KeyId]) -> Vec<u8> {
    keys.concat()
}

/// `None`: somebody has damaged the value. Then no release can be accepted.
pub fn revoked_from_bytes(bytes: &[u8]) -> Option<Vec<KeyId>> {
    let (keys, rest) = bytes.as_chunks();
    rest.is_empty().then(|| keys.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{Artifact, PRODUCT};
    use crate::testing::example::{
        self, keys, package, recovery_key, release, release_key, signature,
    };
    use ed25519_dalek::{Signer, SigningKey};
    use tasklumen_ipc::hex;

    fn check(json: &[u8], sig: &[u8]) -> Result<Verified, UpdateError> {
        check_after(&[], json, sig)
    }

    fn check_after(revoked: &[KeyId], json: &[u8], sig: &[u8]) -> Result<Verified, UpdateError> {
        verify_with(&SignedRelease::new(json, sig)?, &keys(), revoked)
    }

    fn id(key: &SigningKey) -> KeyId {
        key_id(key.verifying_key().as_bytes())
    }

    #[test]
    fn what_a_known_key_has_signed_is_accepted() {
        let release = release("1.4.0", 1, 7);
        let json = example::json(&release);
        for (key, role) in [
            (release_key(), KeyRole::Release),
            (recovery_key(), KeyRole::Recovery),
        ] {
            let verified = check(&json, &signature(&key, &json)).unwrap();
            assert_eq!(verified.release(), &release);
            assert_eq!(verified.signer(), role);
            assert_eq!(verified.hash()[..], Sha256::digest(&json)[..]);
        }
    }

    #[test]
    fn one_changed_bit_is_noticed() {
        let json = example::json(&release("1.4.0", 1, 7));
        let sig = signature(&release_key(), &json);
        for place in 0..json.len() {
            let mut json = json.clone();
            json[place] ^= 1;
            let error = check(&json, &sig).unwrap_err();
            assert_eq!(error, UpdateError::BadSignature, "byte {place}");
        }
        for place in 0..sig.len() {
            let mut sig = sig.clone();
            sig[place] ^= 1;
            let expected = if place < size_of::<KeyId>() {
                UpdateError::UnknownKey
            } else {
                UpdateError::BadSignature
            };
            assert_eq!(check(&json, &sig).unwrap_err(), expected, "byte {place}");
        }
        for json in [&json[1..], &json[..json.len() - 1], b""] {
            assert_eq!(check(json, &sig).unwrap_err(), UpdateError::BadSignature);
        }
    }

    /// What this key signs for another purpose is not a release.
    #[test]
    fn a_signature_without_our_prefix_is_refused() {
        let json = example::json(&release("1.4.0", 1, 7));
        let key = release_key();
        let entry = Sig {
            key_id: id(&key),
            sig: key.sign(&json).to_bytes(),
        };
        let error = check(&json, &entry.to_bytes()).unwrap_err();
        assert_eq!(error, UpdateError::BadSignature);
    }

    /// With this key the same signature fits to every text.
    #[test]
    fn a_weak_key_is_refused() {
        let json = example::json(&release("1.4.0", 1, 7));
        let mut weak = [0; 32];
        weak[0] = 1;
        let mut sig = [0; 64];
        sig[0] = 1;
        let key = VerifyingKey::from_bytes(&weak).unwrap();
        let signed = [CONTEXT, &json].concat();
        let loose = ed25519_dalek::Verifier::verify(&key, &signed, &Signature::from_bytes(&sig));
        assert!(loose.is_ok(), "this test shows nothing");

        let entry = Sig {
            key_id: key_id(&weak),
            sig,
        };
        let sig = entry.to_bytes();
        let signed = SignedRelease::new(&json, &sig).unwrap();
        let error = verify_with(&signed, &[(KeyRole::Release, weak)], &[]).unwrap_err();
        assert_eq!(error, UpdateError::BadSignature);
    }

    /// The second half of a signature is a number below the order of the group. Adding the order
    /// gives another number with the same meaning.
    #[test]
    fn a_second_spelling_of_a_signature_is_refused() {
        let json = example::json(&release("1.4.0", 1, 7));
        let mut sig = signature(&release_key(), &json);
        let order = "edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010";
        let order: [u8; 32] = hex::decode(order).unwrap();
        let mut carry = 0;
        for (digit, more) in sig[Sig::SIZE - 32..].iter_mut().zip(order) {
            let sum = u16::from(*digit) + u16::from(more) + carry;
            *digit = sum as u8;
            carry = sum >> 8;
        }
        assert_eq!(carry, 0, "this test shows nothing");
        assert_eq!(check(&json, &sig).unwrap_err(), UpdateError::BadSignature);
    }

    #[test]
    fn only_our_keys_count() {
        let json = example::json(&release("1.4.0", 1, 7));
        let (known, stranger) = (release_key(), SigningKey::from_bytes(&[9; 32]));
        let [by_us, by_stranger] = [&known, &stranger].map(|key| signature(key, &json));
        assert_eq!(
            check(&json, &by_stranger).unwrap_err(),
            UpdateError::UnknownKey
        );
        // A signature for programs that know another key does no harm, and helps nobody.
        assert!(check(&json, &[&by_stranger[..], &by_us].concat()).is_ok());
        let mut damaged = by_us.clone();
        damaged[Sig::SIZE - 1] ^= 1;
        for sigs in [
            [&by_us[..], &damaged].concat(),
            [&damaged[..], &by_us].concat(),
        ] {
            assert_eq!(check(&json, &sigs).unwrap_err(), UpdateError::BadSignature);
        }
    }

    #[test]
    fn without_keys_nothing_is_accepted() {
        let json = example::json(&release("1.4.0", 1, 7));
        let sig = signature(&release_key(), &json);
        let signed = SignedRelease::new(&json, &sig).unwrap();
        let error = verify_with(&signed, &[], &[]).unwrap_err();
        assert_eq!(error, UpdateError::NoKeys);
    }

    #[test]
    fn a_revoked_key_is_dead() {
        let (old, recovery) = (release_key(), recovery_key());
        let revoked = [id(&old)];
        let json = example::json(&release("1.4.0", 1, 7));
        let by_old = signature(&old, &json);
        let error = check_after(&revoked, &json, &by_old).unwrap_err();
        assert_eq!(error, UpdateError::RevokedKey);

        let both = [by_old, signature(&recovery, &json)].concat();
        let verified = check_after(&revoked, &json, &both).unwrap();
        assert_eq!(verified.signer(), KeyRole::Recovery);
    }

    /// A thief who has the release key cannot lock us out with it.
    #[test]
    fn only_the_recovery_key_revokes() {
        let mut release = release("1.4.0", 1, 7);
        release.revoked_keys = vec![id(&recovery_key())];
        let json = example::json(&release);
        let by_release = signature(&release_key(), &json);
        let by_recovery = signature(&recovery_key(), &json);
        let verified = check(&json, &by_release).unwrap();
        assert!(verified.revoked_keys().is_empty());
        for sig in [by_recovery.clone(), [by_release, by_recovery].concat()] {
            let verified = check(&json, &sig).unwrap();
            assert_eq!(verified.revoked_keys(), release.revoked_keys);
        }
    }

    /// So nobody without a key can give the parser anything to read.
    #[test]
    fn the_signature_comes_before_the_content() {
        let mut other = release("1.4.0", 1, 7);
        other.product = "another".into();
        for (json, reason) in [
            (b"not a release".to_vec(), UpdateError::Malformed),
            (example::json(&other), UpdateError::WrongProduct),
        ] {
            let good = signature(&release_key(), &json);
            assert_eq!(check(&json, &good).unwrap_err(), reason);
            let bad = signature(&release_key(), b"something else");
            assert_eq!(check(&json, &bad).unwrap_err(), UpdateError::BadSignature);
        }
    }

    #[test]
    fn a_manifest_has_a_limit() {
        let mut json = example::json(&release("1.4.0", 1, 7));
        json.resize(MAX_MANIFEST, b' ');
        assert!(check(&json, &signature(&release_key(), &json)).is_ok());
        json.push(b' ');
        let sig = signature(&release_key(), &json);
        assert_eq!(check(&json, &sig).unwrap_err(), UpdateError::TooLarge);
        let by_hand = SignedRelease {
            bytes: &json,
            sigs: BVec::new(),
        };
        let error = verify_with(&by_hand, &keys(), &[]).unwrap_err();
        assert_eq!(error, UpdateError::TooLarge);
    }

    #[test]
    fn there_are_one_to_four_signatures() {
        let json = example::json(&release("1.4.0", 1, 7));
        let sig = signature(&release_key(), &json);
        for count in 1..=4 {
            assert!(check(&json, &sig.repeat(count)).is_ok());
        }
        for wrong in [
            &[][..],
            &sig[1..],
            &sig.repeat(5),
            &[&sig[..], b"\n"].concat(),
        ] {
            assert_eq!(check(&json, wrong).unwrap_err(), UpdateError::Malformed);
        }
    }

    #[test]
    fn only_the_signed_files_for_this_pc_are_unpacked() {
        let payload = example::payload(&[("tasklumen.exe", b"new")]);
        let other = match Target::THIS {
            Target::X64 => Target::Arm64,
            Target::Arm64 => Target::X64,
        };
        let mut release = release("1.4.0", 1, 7);
        release.artifacts = vec![
            Artifact::new(other, Kind::Installed, b"for another PC"),
            Artifact::new(Target::THIS, Kind::Portable, &payload),
        ];
        let open = |kind, payload: &[u8]| {
            let package = package(&release, &release_key(), payload);
            let verified = verify_with(&package.signed()?, &keys(), &[])?;
            let payload = verified.payload(&package, kind)?;
            let files = payload.files().iter();
            Ok(files.map(|file| file.name.to_owned()).collect::<Vec<_>>())
        };
        let files = open(Kind::Portable, &payload);
        assert_eq!(files, Ok(vec!["tasklumen.exe".to_owned()]));
        let error = open(Kind::Installed, &payload);
        assert_eq!(error, Err(UpdateError::WrongTarget));
        let error = open(Kind::Installed, b"for another PC");
        assert_eq!(error, Err(UpdateError::WrongTarget));

        let mut changed = payload.clone();
        *changed.last_mut().unwrap() ^= 1;
        let error = open(Kind::Portable, &changed);
        assert_eq!(error, Err(UpdateError::HashMismatch));
        let error = open(Kind::Portable, &payload[1..]);
        assert_eq!(error, Err(UpdateError::SizeMismatch));
    }

    /// Signed by us, and still not allowed to write a file outside of the folder.
    #[test]
    fn a_signed_payload_is_checked_as_well() {
        let mut payload = example::payload(&[("ab", b"")]);
        let name = payload.len() - 6;
        payload[name..name + 2].copy_from_slice(b"..");
        let mut release = release("1.4.0", 1, 7);
        release.artifacts = vec![Artifact::new(Target::THIS, Kind::Portable, &payload)];
        let package = package(&release, &release_key(), &payload);
        let verified = verify_with(&package.signed().unwrap(), &keys(), &[]).unwrap();
        let error = verified.payload(&package, Kind::Portable).unwrap_err();
        assert_eq!(error, UpdateError::Malformed);
    }

    /// A key with a mistake in it would be noticed only when the first release is refused.
    #[test]
    fn the_keys_of_this_program_can_be_used() {
        for (_, key) in KEYS {
            assert!(!VerifyingKey::from_bytes(key).unwrap().is_weak());
        }
        if let [(_, one), (_, two)] = KEYS {
            assert_ne!(one, two, "then the recovery key recovers nothing");
        }
        assert_eq!(PRODUCT == "tasklumen", TEST_KEYS.is_none());
    }

    #[test]
    fn the_keys_of_a_test_are_read_in_their_order() {
        let (one, two) = ([0x9a; 32], *b"\x00\x0f\xf0\xff0123456789abcdef0123456789ab");
        let keys = format!("{} {}", hex::encode(&one), hex::encode(&two));
        assert_eq!([key(&keys, 0), key(&keys, 65)], [one, two]);
        for wrong in [
            String::new(),
            hex::encode(&one),
            keys.replace(' ', "0"),
            keys.to_uppercase(),
            format!("{keys}0"),
        ] {
            let result = std::panic::catch_unwind(|| (key(&wrong, 0), key(&wrong, 65)));
            assert!(result.is_err(), "{wrong}");
        }
    }

    /// The SHA-256 of 32 zero bytes is known. A program of any age must find its key again.
    #[test]
    fn the_name_of_a_key_stays() {
        let id = key_id(&[0; 32]);
        assert_eq!(hex::encode(&id), "66687aadf862bd77");
    }

    #[test]
    fn the_registry_keeps_every_revoked_key() {
        let keys = [[1; 8], [2; 8]];
        let bytes = revoked_to_bytes(&keys);
        assert_eq!(revoked_from_bytes(&bytes).as_deref(), Some(&keys[..]));
        assert_eq!(revoked_from_bytes(&[]), Some(vec![]));
        assert_eq!(revoked_from_bytes(&bytes[..15]), None);
    }
}
