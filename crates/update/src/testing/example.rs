//! Releases for the tests of this crate, with keys that everybody knows.

use crate::package::{Package, PackedFile, Payload};
use crate::release::{Channel, FORMAT, PRODUCT, Release};
use crate::verify::{CONTEXT, KeyRole, Sig, SignedRelease, Verified, key_id, verify_with};
use ed25519_dalek::{Signer, SigningKey};

/// When every example is published, in seconds since 1970.
pub(crate) const PUBLISHED: i64 = 1_790_000_000;

/// When it expires.
pub(crate) const EXPIRES: i64 = PUBLISHED + 90 * 24 * 60 * 60;

pub(crate) fn release_key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

pub(crate) fn recovery_key() -> SigningKey {
    SigningKey::from_bytes(&[2; 32])
}

pub(crate) fn keys() -> [(KeyRole, [u8; 32]); 2] {
    [
        (KeyRole::Release, release_key()),
        (KeyRole::Recovery, recovery_key()),
    ]
    .map(|(role, key)| (role, key.verifying_key().to_bytes()))
}

/// Without any files.
pub(crate) fn release(version: &str, epoch: u32, seq: u64) -> Release {
    Release {
        format: FORMAT,
        product: PRODUCT.to_owned(),
        channel: Channel::Stable,
        version: version.parse().unwrap(),
        epoch,
        seq,
        published: PUBLISHED,
        expires: EXPIRES,
        artifacts: Vec::new(),
        revoked_keys: Vec::new(),
        notes_url: "https://example.org/notes".to_owned(),
    }
}

pub(crate) fn json(release: &Release) -> Vec<u8> {
    serde_json::to_vec(release).unwrap()
}

/// An entry of `release.sig`.
pub(crate) fn signature(key: &SigningKey, json: &[u8]) -> Vec<u8> {
    let sig = Sig {
        key_id: key_id(key.verifying_key().as_bytes()),
        sig: key.sign(&[CONTEXT, json].concat()).to_bytes(),
    };
    sig.to_bytes()
}

pub(crate) fn verified(release: &Release, key: &SigningKey) -> Verified {
    let json = json(release);
    let sig = signature(key, &json);
    verify_with(&SignedRelease::new(&json, &sig).unwrap(), &keys(), &[]).unwrap()
}

pub(crate) fn payload(files: &[(&str, &[u8])]) -> Vec<u8> {
    let files = files
        .iter()
        .map(|&(name, bytes)| PackedFile { name, bytes });
    Payload::new(files.collect()).unwrap().to_bytes().unwrap()
}

pub(crate) fn package(release: &Release, key: &SigningKey, payload: &[u8]) -> Package {
    let json = json(release);
    Package::join(&json, &signature(key, &json), payload).unwrap()
}
