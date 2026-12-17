//! What `release.json` says. An old app refuses a field that it does not know, so this never
//! changes. A new format gets a new name of the file.

use crate::UpdateError;
use crate::order::Order;
use crate::verify::TEST_KEYS;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use tasklumen_ipc::version::AppVersion;

/// [`Release::format`].
pub const FORMAT: u32 = 1;

/// [`Release::product`]. A build that trusts the keys of a test has another one, so it never takes
/// a real release, and the other way round.
pub const PRODUCT: &str = if TEST_KEYS.is_some() {
    "tasklumen-test"
} else {
    "tasklumen"
};

/// The most entries in [`Release::artifacts`].
pub const MAX_ARTIFACTS: usize = 16;

/// The first 8 bytes of the SHA-256 of a public key.
pub type KeyId = [u8; 8];

/// One that comes from outside exists only inside a [`crate::verify::Verified`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Release {
    pub format: u32,
    pub product: String,
    pub channel: Channel,
    pub version: Version,
    /// Raised only by a release that is signed with the recovery key.
    pub epoch: u32,
    /// One more for every signed manifest of any channel. Starts again in a new epoch.
    pub seq: u64,
    /// Seconds since 1970.
    pub published: i64,
    /// After this time nothing is installed from it, because a newer one must exist by then.
    pub expires: i64,
    pub artifacts: Vec<Artifact>,
    /// Counts only if the recovery key has signed this.
    #[serde(with = "hex_list")]
    pub revoked_keys: Vec<KeyId>,
    /// For the user to open. No program with administrator rights reads it.
    pub notes_url: String,
}

/// How a [`Release`] is read. `Release` itself has no way to be read from a file, so nobody can
/// forget the signature.
#[derive(Deserialize)]
#[serde(remote = "Release", deny_unknown_fields)]
struct Unverified {
    format: u32,
    product: String,
    channel: Channel,
    version: Version,
    epoch: u32,
    seq: u64,
    published: i64,
    expires: i64,
    artifacts: Vec<Artifact>,
    #[serde(with = "hex_list")]
    revoked_keys: Vec<KeyId>,
    notes_url: String,
}

/// Reads a `release.json`. Whoever calls it has checked the signature, or keeps the release for
/// itself.
pub(crate) fn parse(json: &[u8]) -> Result<Release, UpdateError> {
    let mut text = serde_json::Deserializer::from_slice(json);
    let release = Unverified::deserialize(&mut text)
        .and_then(|release| text.end().map(|()| release))
        .map_err(|_| UpdateError::Malformed)?;
    if release.product != PRODUCT {
        return Err(UpdateError::WrongProduct);
    }
    if !release.is_well_formed() {
        return Err(UpdateError::Malformed);
    }
    Ok(release)
}

/// For the tool that makes a release: the name of the package for this payload, if the manifest
/// means these bytes. Nobody has looked at a signature, so the answer is not the release.
pub fn name_package(json: &[u8], payload: &[u8]) -> Result<String, UpdateError> {
    let release = parse(json)?;
    let mut artifacts = release.artifacts.iter();
    let found = artifacts.find(|artifact| artifact.check(payload).is_ok());
    let artifact = found.ok_or(UpdateError::HashMismatch)?;
    Ok(release.package_name(artifact.target, artifact.kind))
}

impl Release {
    pub fn order(&self) -> Order {
        Order {
            epoch: self.epoch,
            seq: self.seq,
        }
    }

    pub fn artifact(&self, target: Target, kind: Kind) -> Option<&Artifact> {
        let mut artifacts = self.artifacts.iter();
        artifacts.find(|artifact| (artifact.target, artifact.kind) == (target, kind))
    }

    /// The name on the server of the package for such a copy. It says which manifest lies in the
    /// package. So when the same version is signed again, the package for an old app, which does
    /// not know the new key, is still there.
    pub fn package_name(&self, target: Target, kind: Kind) -> String {
        let Order { epoch, seq } = self.order();
        format!(
            "{PRODUCT}-{}-{target}-{kind}-{epoch}.{seq}.pkg",
            self.version
        )
    }

    fn is_well_formed(&self) -> bool {
        let found = |artifact: &Artifact| self.artifact(artifact.target, artifact.kind);
        self.format == FORMAT
            && self.artifacts.len() <= MAX_ARTIFACTS
            // Each one is the only one for its kind of PC and of copy.
            && self.artifacts.iter().all(|one| found(one).is_some_and(|it| std::ptr::eq(it, one)))
            // Setup makes the name of a folder of it.
            && AppVersion::new(&self.version.to_string()).is_ok()
            && is_link(&self.notes_url)
    }
}

/// The app opens the address, so it must not be the name of a file or of another program.
fn is_link(url: &str) -> bool {
    let rest = url.strip_prefix("https://").unwrap_or_default();
    !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The payload of one package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub target: Target,
    pub kind: Kind,
    pub size: u64,
    #[serde(with = "hex")]
    pub sha256: [u8; 32],
}

impl Artifact {
    /// For the tool that makes a release.
    pub fn new(target: Target, kind: Kind, payload: &[u8]) -> Self {
        Self {
            target,
            kind,
            // Always fits.
            size: u64::try_from(payload.len()).unwrap_or(u64::MAX),
            sha256: Sha256::digest(payload).into(),
        }
    }

    /// Whether these are the bytes that the release means.
    pub fn check(&self, payload: &[u8]) -> Result<(), UpdateError> {
        let payload = Self::new(self.target, self.kind, payload);
        if payload.size != self.size {
            return Err(UpdateError::SizeMismatch);
        }
        if payload.sha256 != self.sha256 {
            return Err(UpdateError::HashMismatch);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    X64,
    Arm64,
}

impl Target {
    /// What this program was built for.
    pub const THIS: Self = if cfg!(target_arch = "aarch64") {
        Self::Arm64
    } else {
        Self::X64
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// For the copy in Program Files.
    Installed,
    /// For a per-user copy and for a portable one.
    Portable,
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        })
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Installed => "installed",
            Self::Portable => "portable",
        })
    }
}

/// Bytes are written as text, such as `"00ff"`.
pub(crate) mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use tasklumen_ipc::hex;

    pub(crate) fn serialize<S: Serializer, const N: usize>(
        bytes: &[u8; N],
        to: S,
    ) -> Result<S::Ok, S::Error> {
        to.serialize_str(&hex::encode(bytes))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
        from: D,
    ) -> Result<[u8; N], D::Error> {
        let text = String::deserialize(from)?;
        hex::decode(&text).ok_or_else(|| D::Error::custom("not the right number of hex digits"))
    }
}

mod hex_list {
    use super::KeyId;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Entry(#[serde(with = "super::hex")] KeyId);

    pub(super) fn serialize<S: Serializer>(keys: &[KeyId], to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(keys.iter().map(|key| Entry(*key)))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<KeyId>, D::Error> {
        let keys = Vec::<Entry>::deserialize(from)?;
        Ok(keys.into_iter().map(|key| key.0).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"{
        "format": 1,
        "product": "tasklumen",
        "channel": "beta",
        "version": "1.4.0-beta.2",
        "epoch": 2,
        "seq": 17,
        "published": 1790000000,
        "expires": 1797776000,
        "artifacts": [{
            "target": "arm64",
            "kind": "portable",
            "size": 12345,
            "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        }],
        "revoked_keys": ["0123456789abcdef"],
        "notes_url": "https://example.com/notes"
    }"#;

    fn read(text: &str) -> Option<Release> {
        Unverified::deserialize(&mut serde_json::Deserializer::from_str(text)).ok()
    }

    /// [`TEXT`] for the product of this build, with one change.
    fn text(from: &str, to: &str) -> String {
        assert!(TEXT.contains(from), "{from}");
        TEXT.replace(from, to)
            .replace(r#""tasklumen""#, &format!("{PRODUCT:?}"))
    }

    /// Apps of every age read these files.
    #[test]
    fn the_spelling_of_the_manifest_stays() {
        let release = read(TEXT).unwrap();
        assert_eq!(release.order(), Order { epoch: 2, seq: 17 });
        assert_eq!(release.version.to_string(), "1.4.0-beta.2");
        assert_eq!(release.channel, Channel::Beta);
        assert_eq!(release.artifacts[0].target, Target::Arm64);
        assert_eq!(release.artifacts[0].kind, Kind::Portable);
        assert_eq!(release.artifacts[0].sha256[..3], [0xba, 0x78, 0x16]);
        assert_eq!(
            release.revoked_keys,
            [0x0123_4567_89ab_cdef_u64.to_be_bytes()]
        );

        let written = serde_json::to_string(&release).unwrap();
        let without_spaces: String = TEXT.split_whitespace().collect();
        assert_eq!(written, without_spaces);
    }

    #[test]
    fn what_we_do_not_write_is_refused() {
        for (from, to) in [
            (r#""format": 1"#, r#""format": 1, "more": 1"#),
            (r#""size": 12345"#, r#""size": 12345, "more": 1"#),
            (r#""seq": 17,"#, ""),
            (r#""seq": 17"#, r#""seq": -1"#),
            (r#""beta""#, r#""Beta""#),
            (r#""1.4.0-beta.2""#, r#""1.4""#),
            ("ba7816", "BA7816"),
            ("ba7816", "7816"),
            ("cdef", "cdef00"),
        ] {
            assert!(TEXT.contains(from), "{from}");
            assert_eq!(read(&TEXT.replace(from, to)), None, "{to}");
        }
    }

    #[test]
    fn a_manifest_that_makes_no_sense_is_refused() {
        assert!(parse(text("", "").as_bytes()).is_ok());
        let twice = r#"}, {"target": "arm64", "kind": "portable", "size": 1, "sha256": "00"}]"#;
        let twice = twice.replace("00", &"0".repeat(64));
        for (from, to) in [
            (r#""format": 1"#, r#""format": 2"#),
            ("}]", twice.as_str()),
            ("1.4.0-beta.2", "1.4.0-Beta"),
            ("1.4.0-beta.2", "1.4.0+build"),
            ("1.4.0-beta.2", "1.4.0-a-b"),
            ("https://example.com/notes", ""),
            ("https://example.com/notes", "https://"),
            ("https://example.com/notes", "http://example.com/notes"),
            ("https://example.com/notes", "file:///C:/a.exe"),
            ("https://example.com/notes", "https://example.com/a b"),
            ("https://example.com/notes", r"https://example.com/\n"),
        ] {
            let text = text(from, to);
            assert!(read(&text).is_some(), "{to}");
            assert_eq!(parse(text.as_bytes()), Err(UpdateError::Malformed), "{to}");
        }
        let behind = text("", "") + "{}";
        assert_eq!(parse(behind.as_bytes()), Err(UpdateError::Malformed));
        assert_eq!(parse(b""), Err(UpdateError::Malformed));
        let two = text("}]", &twice.replace("arm64", "x64"));
        assert!(parse(two.as_bytes()).is_ok());
    }

    #[test]
    fn another_product_is_refused() {
        for product in ["", "tasklumen2", "Tasklumen", "tasklumen-other"] {
            let text = TEXT.replace(r#""tasklumen""#, &format!("{product:?}"));
            assert_eq!(parse(text.as_bytes()), Err(UpdateError::WrongProduct));
        }
    }

    /// The hash in [`TEXT`] is the one of "abc".
    #[test]
    fn a_payload_is_compared_with_its_entry() {
        let release = parse(text(r#""size": 12345"#, r#""size": 3"#).as_bytes()).unwrap();
        let entry = release.artifact(Target::Arm64, Kind::Portable).unwrap();
        assert_eq!(entry.check(b"abc"), Ok(()));
        assert_eq!(entry.check(b"abd"), Err(UpdateError::HashMismatch));
        assert_eq!(entry.check(b"ab"), Err(UpdateError::SizeMismatch));
        assert_eq!(entry.check(b"abcd"), Err(UpdateError::SizeMismatch));
        assert_eq!(*entry, Artifact::new(entry.target, entry.kind, b"abc"));
        assert_eq!(release.artifact(Target::Arm64, Kind::Installed), None);
    }

    /// Apps of every age ask for this name.
    #[test]
    fn the_name_of_a_package_stays() {
        let text = text(r#""size": 12345"#, r#""size": 3"#);
        let name = name_package(text.as_bytes(), b"abc").unwrap();
        let expected = format!("{PRODUCT}-1.4.0-beta.2-arm64-portable-2.17.pkg");
        assert_eq!(name, expected);
        let other = name_package(text.as_bytes(), b"abd");
        assert_eq!(other, Err(UpdateError::HashMismatch));
    }
}
