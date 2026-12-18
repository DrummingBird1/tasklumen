//! What only a test may do.

#[cfg(test)]
pub(crate) mod example;

use crate::UpdateError;
use crate::release::{self, KeyId, Release};
use crate::verify::{KeyRole, SignedRelease, Verified, verify_with};

/// [`crate::verify::verify`] with keys that the test has made.
pub fn verify_for_test(
    release: &SignedRelease,
    keys: &[(KeyRole, [u8; 32])],
    revoked: &[KeyId],
) -> Result<Verified, UpdateError> {
    verify_with(release, keys, revoked)
}

/// Reads a `release.json` without a signature: the part of [`crate::verify::verify`] that a thief
/// with a key could attack.
pub fn parse_release(bytes: &[u8]) -> Result<Release, UpdateError> {
    release::parse(bytes)
}
