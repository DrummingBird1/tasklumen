//! Makes the files of a release. It is never shipped.
//!
//! The machines that build a release [`pack`] the programs and [`draft`] the manifest. The
//! maintainer does the rest on his own PC, because the keys never leave it: [`sign`] the manifest,
//! and make one [`package`] for each payload. The tests of setup do all of it with keys of their
//! own.
//!
//! Each step reads its result back with the code of the app, so a file that the app would refuse
//! is never written. README.md describes a whole release.

pub mod cli;

use anyhow::{Context, Result, anyhow, ensure};
use ed25519_dalek::{Signer, SigningKey};
use semver::Version;
use tasklumen_ipc::hex;
use tasklumen_ipc::names::file;
use tasklumen_ipc::version::AppVersion;
use tasklumen_update::order::Order;
use tasklumen_update::package::{Package, PackedFile, Payload, is_file_name};
use tasklumen_update::release::{
    Artifact, Channel, FORMAT, KeyId, Kind, PRODUCT, Release, Target, name_package,
};
use tasklumen_update::verify::{CONTEXT, KeyRole, Sig, SignedRelease, is_accepted_with, key_id};

/// How long a manifest is good for, in seconds. By then there must be a newer one.
const GOOD_FOR: i64 = 90 * 24 * 60 * 60;

/// The secret half of a key. It is written to a file only where the maintainer says so, and never
/// shown.
pub struct Key(SigningKey);

impl Key {
    /// A new one, from the random numbers of the operating system.
    pub fn new() -> Result<Self> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).context("there are no random numbers")?;
        Ok(Self(SigningKey::from_bytes(&secret)))
    }

    /// The half that programs know: see [`tasklumen_update::verify::KEYS`].
    pub fn public(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    pub fn id(&self) -> KeyId {
        key_id(&self.public())
    }

    /// For the file of the maintainer.
    fn to_text(&self) -> String {
        hex::encode(&self.0.to_bytes()) + "\n"
    }

    fn from_text(text: &str) -> Result<Self> {
        let secret = hex::decode(text.trim_ascii());
        // The text may be a secret with a mistake in it, so nobody repeats it.
        let secret = secret.context("not a key: that is 64 hex digits in lower case")?;
        Ok(Self(SigningKey::from_bytes(&secret)))
    }
}

/// A payload: the table of names, lengths and bytes that
/// [`Payload::parse`](tasklumen_update::package::Payload::parse) reads. The same files give the
/// same bytes, in whatever order they come.
pub fn pack(files: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    for (name, _) in files {
        // An exchange of the files uses the two endings. The marker would change what kind of copy
        // this is, and setup writes the list itself.
        let ours = name.ends_with(".new") || name.ends_with(".old");
        let ours = ours || [file::PORTABLE, file::LIST].contains(name);
        ensure!(
            is_file_name(name) && !ours,
            "{name:?} cannot be the name of a file"
        );
    }
    let files = files
        .iter()
        .map(|&(name, bytes)| PackedFile { name, bytes });
    let payload = Payload::new(files.collect())
        .and_then(|payload| payload.to_bytes())
        .context("the same name twice, or too many files")?;
    Payload::parse(&payload)?;
    Ok(payload)
}

/// The manifest for these payloads, with their sizes and hashes. It belongs to the beta channel if
/// its version does, is good for 90 days, and declares no keys invalid.
pub fn draft(
    version: Version,
    order: Order,
    published: i64,
    payloads: &[(Target, Kind, &[u8])],
) -> Result<Release> {
    AppVersion::new(&version.to_string())?;
    // A program that a developer has built has the number 0 in both places.
    ensure!(
        order.epoch > 0 && order.seq > 0,
        "epochs and numbers begin with 1"
    );
    ensure!(!payloads.is_empty(), "a release needs at least one payload");
    let channel = if version.pre.is_empty() {
        Channel::Stable
    } else {
        Channel::Beta
    };
    let artifacts = payloads
        .iter()
        .map(|&(target, kind, payload)| {
            Payload::parse(payload).with_context(|| format!("the payload for {target} {kind}"))?;
            Ok(Artifact::new(target, kind, payload))
        })
        .collect::<Result<_>>()?;
    let release = Release {
        format: FORMAT,
        product: PRODUCT.to_owned(),
        channel,
        notes_url: format!("{}/releases/tag/v{version}", env!("CARGO_PKG_REPOSITORY")),
        version,
        epoch: order.epoch,
        seq: order.seq,
        published,
        expires: published
            .checked_add(GOOD_FOR)
            .context("this date does not exist")?,
        artifacts,
        revoked_keys: Vec::new(),
    };
    let json = to_json(&release)?;
    for (_, _, payload) in payloads {
        name_package(&json, payload).context("no app would accept this manifest")?;
    }
    Ok(release)
}

/// `release.json`, for people as well as for the app.
pub fn to_json(release: &Release) -> Result<Vec<u8>> {
    let mut json = serde_json::to_vec_pretty(release)?;
    json.push(b'\n');
    Ok(json)
}

/// What is published beside the packages.
#[derive(Clone, Debug)]
pub struct Signed {
    /// `release.json`.
    pub json: Vec<u8>,
    /// `release.sig`.
    pub sig: Vec<u8>,
}

pub fn sign(release: &Release, keys: &[&Key]) -> Result<Signed> {
    let json = to_json(release)?;
    let sig = sign_json(&json, keys)?;
    Ok(Signed { json, sig })
}

/// `release.sig` for a `release.json` with exactly these bytes.
pub fn sign_json(json: &[u8], keys: &[&Key]) -> Result<Vec<u8>> {
    ensure!((1..=4).contains(&keys.len()), "one to four keys can sign");
    let text = [CONTEXT, json].concat();
    let entries = keys.iter().map(|key| Sig {
        key_id: key.id(),
        sig: key.0.sign(&text).to_bytes(),
    });
    let sig: Vec<u8> = entries.flat_map(Sig::to_bytes).collect();
    let signed = SignedRelease::new(json, &sig)?;
    for key in keys {
        // Each key on its own, like an app that knows only this one.
        is_accepted_with(&[(KeyRole::Release, key.public())], &signed)
            .map_err(|error| anyhow!("no app would accept this manifest: {error}"))?;
    }
    Ok(sig)
}

/// The file that the app downloads: see [`tasklumen_update::package::Package`].
pub fn package(signed: &Signed, payload: &[u8]) -> Result<Vec<u8>> {
    let package = Package::join(&signed.json, &signed.sig, payload)?;
    package.name().context("no app would accept this package")?;
    Ok(package.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_update::UpdateError;
    use tasklumen_update::testing::verify_for_test;
    use tasklumen_update::verify::Verified;

    const NOW: i64 = 1_790_000_000;
    const FIRST: Order = Order { epoch: 1, seq: 1 };

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn verify(signed: &Signed, role: KeyRole, key: &Key) -> Result<Verified, UpdateError> {
        let signed = SignedRelease::new(&signed.json, &signed.sig)?;
        verify_for_test(&signed, &[(role, key.public())], &[])
    }

    #[test]
    fn a_release_goes_the_whole_way() {
        let installed = pack(&[("tl.exe", b"two"), ("tasklumen.exe", b"one")]).unwrap();
        let portable = pack(&[("tasklumen.exe", b"one")]).unwrap();
        let payloads = [
            (Target::THIS, Kind::Installed, &installed[..]),
            (Target::THIS, Kind::Portable, &portable[..]),
        ];
        let order = Order { epoch: 3, seq: 8 };
        let release = draft(version("1.4.0"), order, NOW, &payloads).unwrap();
        assert_eq!((release.channel, release.order()), (Channel::Stable, order));
        assert_eq!(release.expires - release.published, 90 * 86_400);
        assert!(release.notes_url.ends_with("/releases/tag/v1.4.0"));

        let key = Key::new().unwrap();
        let signed = sign(&release, &[&key]).unwrap();
        for (_, kind, payload) in payloads {
            let package = package(&signed, payload).unwrap();
            let package = Package::parse(package).unwrap();
            let keys = [(KeyRole::Release, key.public())];
            let verified = verify_for_test(&package.signed().unwrap(), &keys, &[]).unwrap();
            assert_eq!(*verified.release(), release);
            let found = verified.payload(&package, kind).unwrap();
            let expected = Payload::parse(payload).unwrap();
            let names = |payload: &Payload| {
                let files = payload.files().iter();
                files.map(|file| file.name.to_owned()).collect::<Vec<_>>()
            };
            assert_eq!(names(&found), names(&expected));
        }
    }

    #[test]
    fn a_recovery_release_revokes_the_old_key() {
        let payload = pack(&[("tasklumen.exe", b"one")]).unwrap();
        let payloads = [(Target::THIS, Kind::Installed, &payload[..])];
        let (old, recovery) = (Key::new().unwrap(), Key::new().unwrap());
        let mut release = draft(version("1.5.0"), FIRST, NOW, &payloads).unwrap();
        release.revoked_keys = vec![old.id()];
        let signed = sign(&release, &[&recovery]).unwrap();
        let verified = verify(&signed, KeyRole::Recovery, &recovery).unwrap();
        assert_eq!(verified.revoked_keys(), [old.id()]);
        let by_old = verify(&signed, KeyRole::Release, &old).unwrap_err();
        assert_eq!(by_old, UpdateError::UnknownKey);
    }

    #[test]
    fn every_key_of_a_signature_counts() {
        let payload = pack(&[("tasklumen.exe", b"one")]).unwrap();
        let payloads = [(Target::THIS, Kind::Installed, &payload[..])];
        let release = draft(version("1.5.0-beta.1"), FIRST, NOW, &payloads).unwrap();
        assert_eq!(release.channel, Channel::Beta);
        let keys = [Key::new().unwrap(), Key::new().unwrap()];
        let signed = sign(&release, &[&keys[0], &keys[1]]).unwrap();
        for key in &keys {
            assert!(verify(&signed, KeyRole::Release, key).is_ok());
        }
        assert!(sign(&release, &[]).is_err());
        assert!(sign(&release, &[&keys[0]; 5]).is_err());
    }

    #[test]
    fn a_file_that_an_exchange_would_need_is_not_packed() {
        for name in [
            "tasklumen.exe.old",
            "tl.exe.new",
            "tasklumen.portable",
            "files.lst",
            "Tasklumen.exe",
            "../tasklumen.exe",
            "nul",
            "",
        ] {
            assert!(pack(&[(name, b"")]).is_err(), "{name}");
        }
        assert!(pack(&[("a", b"1"), ("a", b"2")]).is_err());
        assert!(pack(&[("license.txt", b"")]).is_ok());
    }

    #[test]
    fn a_manifest_that_no_app_accepts_is_not_written() {
        let payload = pack(&[("tasklumen.exe", b"one")]).unwrap();
        let good = (Target::X64, Kind::Installed, &payload[..]);
        let draft = |text, epoch, seq, published, payloads: &[_]| {
            draft(version(text), Order { epoch, seq }, published, payloads)
        };
        assert!(draft("1.4.0", 1, 1, NOW, &[good]).is_ok());
        assert!(draft("1.4.0+build", 1, 1, NOW, &[good]).is_err());
        assert!(draft("1.4.0-Beta", 1, 1, NOW, &[good]).is_err());
        assert!(draft("1.4.0", 0, 1, NOW, &[good]).is_err());
        assert!(draft("1.4.0", 1, 0, NOW, &[good]).is_err());
        assert!(draft("1.4.0", 1, 1, i64::MAX, &[good]).is_err());
        assert!(draft("1.4.0", 1, 1, NOW, &[]).is_err());
        assert!(draft("1.4.0", 1, 1, NOW, &[good, good]).is_err());
        let damaged = (Target::X64, Kind::Installed, &payload[1..]);
        assert!(draft("1.4.0", 1, 1, NOW, &[damaged]).is_err());
    }

    #[test]
    fn a_package_has_only_the_payload_of_its_manifest() {
        let [one, two] = [b"one", b"two"].map(|bytes| pack(&[("a.exe", bytes)]).unwrap());
        let payloads = [(Target::X64, Kind::Installed, &one[..])];
        let release = draft(version("1.4.0"), FIRST, NOW, &payloads).unwrap();
        let signed = sign(&release, &[&Key::new().unwrap()]).unwrap();
        assert!(package(&signed, &one).is_ok());
        assert!(package(&signed, &two).is_err());
        let sig = signed.sig[1..].to_vec();
        assert!(package(&Signed { sig, ..signed }, &one).is_err());
    }

    #[test]
    fn a_key_survives_its_file() {
        let key = Key::new().unwrap();
        assert_ne!(key.public(), Key::new().unwrap().public());
        let again = Key::from_text(&key.to_text()).unwrap();
        assert_eq!(again.public(), key.public());
        for wrong in ["", "00", &"g".repeat(64), &"00".repeat(33)] {
            let error = Key::from_text(wrong).err().unwrap();
            assert!(wrong.is_empty() || !format!("{error:?}").contains(wrong));
        }
    }
}
