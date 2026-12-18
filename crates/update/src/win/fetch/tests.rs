use super::*;
use crate::order::Order;
use crate::release::{Artifact, Release};
use crate::testing::example::{
    self, EXPIRES, PUBLISHED, keys, recovery_key, release, release_key, signature,
};
use crate::verify::key_id;
use crate::win::http::tests::{TestServer, reply};
use ed25519_dalek::SigningKey;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The files on a server, which a test exchanges while it runs.
#[derive(Clone, Default)]
struct Files(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl Files {
    fn put(&self, path: &str, bytes: &[u8]) {
        let path = format!("/{path}");
        self.0.lock().unwrap().insert(path, bytes.to_vec());
    }

    /// `name` is `release` or `recovery`.
    fn publish(&self, folder: &str, name: &str, release: &Release, key: &SigningKey) {
        let json = example::json(release);
        self.put(&format!("{folder}/{name}.json"), &json);
        self.put(&format!("{folder}/{name}.sig"), &signature(key, &json));
    }

    fn serve(&self) -> TestServer {
        let files = self.0.clone();
        TestServer::new(move |path, stream| {
            let file = files.lock().unwrap().get(path).cloned();
            match file {
                Some(bytes) => reply(stream, "200 OK", &bytes),
                None => reply(stream, "404 Not Found", b"no such file"),
            }
        })
    }
}

fn installed(version: &str, epoch: u32, seq: u64) -> Installed {
    Installed {
        version: version.parse().unwrap(),
        order: Order { epoch, seq },
    }
}

fn known(installed: &Installed) -> Known<'_> {
    Known {
        channel: Channel::Stable,
        installed,
        seen: None,
        revoked: &[],
    }
}

fn ask(
    server: &TestServer,
    keys: &[(KeyRole, [u8; 32])],
    known: Known,
    now: i64,
) -> Result<(Verified, Offer), FetchError> {
    let address = &server.address;
    Server { address, keys }.check(known, now)
}

fn refused(result: Result<(Verified, Offer), FetchError>) -> UpdateError {
    match result.unwrap_err() {
        FetchError::Release(error) => error,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_version_is_offered() {
    let files = Files::default();
    files.publish("stable", "release", &release("1.5.0", 1, 6), &release_key());
    let server = files.serve();
    let have = installed("1.4.0", 1, 5);
    let (found, offer) = ask(&server, &keys(), known(&have), PUBLISHED).unwrap();
    assert_eq!(offer, Offer::Install);
    assert_eq!(found.release().version.to_string(), "1.5.0");
    assert_eq!(
        server.paths(),
        ["/stable/release.json", "/stable/release.sig"]
    );

    // The user closes the offer. The same manifest comes again tomorrow, an older one does not.
    let seen = Seen::of(&found);
    let known = Known {
        seen: Some(&seen),
        ..known(&have)
    };
    let (_, offer) = ask(&server, &keys(), known, PUBLISHED).unwrap();
    assert_eq!(offer, Offer::Install);
    files.publish("stable", "release", &release("1.4.9", 1, 5), &release_key());
    let error = refused(ask(&server, &keys(), known, PUBLISHED));
    let stale = UpdateError::Stale {
        seen: Order { epoch: 1, seq: 6 },
        got: Order { epoch: 1, seq: 5 },
    };
    assert_eq!(error, stale);
}

#[test]
fn without_keys_nobody_asks_the_server() {
    let files = Files::default();
    files.publish("stable", "release", &release("1.5.0", 1, 6), &release_key());
    let server = files.serve();
    let have = installed("1.4.0", 1, 5);
    let error = refused(ask(&server, &[], known(&have), PUBLISHED));
    assert_eq!(error, UpdateError::NoKeys);
    assert!(server.paths().is_empty());
}

#[test]
fn what_is_wrong_is_never_offered() {
    let files = Files::default();
    let server = files.serve();
    let have = installed("1.4.0", 1, 5);
    let ask = |now| ask(&server, &keys(), known(&have), now);
    assert_eq!(ask(PUBLISHED).unwrap_err(), FetchError::Server(404));

    files.publish("stable", "release", &release("1.5.0", 1, 6), &release_key());
    assert_eq!(refused(ask(EXPIRES + 1)), UpdateError::Expired);
    // A manifest with the signature of another one.
    files.put(
        "stable/release.json",
        &example::json(&release("1.6.0", 1, 7)),
    );
    assert_eq!(refused(ask(PUBLISHED)), UpdateError::BadSignature);
    files.put("stable/release.json", &vec![b' '; MAX_MANIFEST + 1]);
    assert_eq!(refused(ask(PUBLISHED)), UpdateError::TooLarge);
    files.publish("stable", "release", &release("1.5.0", 1, 6), &release_key());
    files.put("stable/release.sig", &[0; MAX_SIG + 1]);
    assert_eq!(refused(ask(PUBLISHED)), UpdateError::TooLarge);
    files.put(
        "stable/release.sig",
        b"<html>sign in to this network</html>",
    );
    assert_eq!(refused(ask(PUBLISHED)), UpdateError::Malformed);
    files.publish(
        "stable",
        "release",
        &release("1.5.0", 1, 99_999),
        &release_key(),
    );
    assert_eq!(refused(ask(PUBLISHED)), UpdateError::Jump);
    // None of these is a reason to ask for the release of the recovery key.
    assert!(!server.paths().iter().any(|path| path.contains("recovery")));
}

#[test]
fn beta_versions_are_for_those_who_want_them() {
    let mut beta = release("1.5.0-beta.1", 1, 6);
    beta.channel = Channel::Beta;
    let files = Files::default();
    files.publish("beta", "release", &beta, &release_key());
    // This should never happen.
    files.publish("stable", "release", &beta, &release_key());
    let server = files.serve();
    let have = installed("1.4.0", 1, 5);
    let error = refused(ask(&server, &keys(), known(&have), PUBLISHED));
    assert_eq!(error, UpdateError::WrongChannel);

    let known = Known {
        channel: Channel::Beta,
        ..known(&have)
    };
    let (_, offer) = ask(&server, &keys(), known, PUBLISHED).unwrap();
    assert_eq!(offer, Offer::Install);
    files.publish("beta", "release", &release("1.5.0", 1, 7), &release_key());
    let (found, offer) = ask(&server, &keys(), known, PUBLISHED).unwrap();
    assert_eq!(offer, Offer::Install);
    assert_eq!(found.release().channel, Channel::Stable);
}

/// The release key was stolen. A very old app finds its way over the release of the recovery
/// key to the newest one, also years later.
#[test]
fn the_recovery_key_is_a_bridge() {
    let years_later = EXPIRES + 5 * 365 * 24 * 60 * 60;
    let new_key = SigningKey::from_bytes(&[3; 32]);
    let mut bridge = release("2.0.0", 2, 1);
    bridge.revoked_keys = vec![key_id(release_key().verifying_key().as_bytes())];
    let mut newest = release("2.7.0", 2, 30);
    newest.expires = years_later;
    let files = Files::default();
    files.publish("stable", "release", &newest, &new_key);
    let server = files.serve();

    let old_keys = keys();
    let have = installed("1.4.0", 1, 5);
    let error = refused(ask(&server, &old_keys, known(&have), years_later));
    assert_eq!(error, UpdateError::UnknownKey, "there is no bridge yet");
    files.publish("stable", "recovery", &bridge, &recovery_key());
    let (found, offer) = ask(&server, &old_keys, known(&have), years_later).unwrap();
    assert_eq!((found.release(), offer), (&bridge, Offer::Install));
    assert_eq!(found.signer(), KeyRole::Recovery);
    assert_eq!(found.revoked_keys(), bridge.revoked_keys);

    // The new app has the new key in it.
    let mut new_keys = old_keys;
    new_keys[0].1 = new_key.verifying_key().to_bytes();
    let seen = Seen::of(&found);
    let have = installed("2.0.0", 2, 1);
    let known = Known {
        seen: Some(&seen),
        revoked: &bridge.revoked_keys,
        ..known(&have)
    };
    let (found, offer) = ask(&server, &new_keys, known, years_later).unwrap();
    assert_eq!((found.release(), offer), (&newest, Offer::Install));

    // The thief still has the old key and the server. All that is left is the bridge, and that
    // one is here already and too old to show that there is nothing newer.
    let mut bad = release("9.0.0", 2, 31);
    bad.expires = years_later;
    files.publish("stable", "release", &bad, &release_key());
    let error = refused(ask(&server, &new_keys, known, years_later));
    assert_eq!(error, UpdateError::Expired);
    // An app that keeps the old key for a while after its end is as safe.
    let (found, offer) = ask(&server, &old_keys, known, PUBLISHED).unwrap();
    assert_eq!((found.release(), offer), (&bridge, Offer::Nothing));
}

/// A release with one package for this PC, and what the server has for it.
fn with_package(files: &Files) -> (Verified, String, Package) {
    let payload = example::payload(&[("tasklumen.exe", &[7; 100_000])]);
    let mut release = release("1.5.0", 1, 6);
    release.artifacts = vec![Artifact::new(Target::THIS, Kind::Portable, &payload)];
    let package = example::package(&release, &release_key(), &payload);
    let name = release.package_name(Target::THIS, Kind::Portable);
    let path = format!("stable/{name}");
    files.put(&path, package.as_bytes());
    (example::verified(&release, &release_key()), path, package)
}

fn get(
    server: &TestServer,
    release: &Verified,
    kind: Kind,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<Package, FetchError> {
    let (address, keys) = (&server.address, &keys());
    Server { address, keys }.package(release, kind, progress)
}

#[test]
fn a_package_arrives_and_is_checked() {
    let files = Files::default();
    let (release, path, package) = with_package(&files);
    let server = files.serve();
    let size = release.release().artifacts[0].size;
    let mut steps = Vec::new();
    let found = get(&server, &release, Kind::Portable, &mut |bytes, all| {
        assert_eq!(all, size);
        steps.push(bytes);
        true
    });
    assert!(found.unwrap().as_bytes() == package.as_bytes());
    assert!(steps.is_sorted() && steps.last() == Some(&size));
    assert_eq!(server.paths(), [format!("/{path}")]);

    let installed = get(&server, &release, Kind::Installed, &mut |_, _| true);
    assert_eq!(installed.unwrap_err(), UpdateError::WrongTarget.into());
    let stopped = get(&server, &release, Kind::Portable, &mut |_, _| false);
    assert_eq!(stopped.unwrap_err(), FetchError::Cancelled);
}

#[test]
fn a_wrong_package_gets_one_more_chance() {
    let files = Files::default();
    let (release, path, package) = with_package(&files);
    let server = files.serve();
    let get = || get(&server, &release, Kind::Portable, &mut |_, _| true);
    let good = package.as_bytes();

    let mut damaged = good.to_vec();
    *damaged.last_mut().unwrap() ^= 1;
    files.put(&path, &damaged);
    assert_eq!(get().unwrap_err(), UpdateError::HashMismatch.into());
    assert_eq!(server.paths().len(), 2);

    files.put(&path, &good[..good.len() - 1]);
    assert_eq!(get().unwrap_err(), UpdateError::Malformed.into());
    let larger = [good, &[0; MAX_MANIFEST + MAX_SIG][..]].concat();
    files.put(&path, &larger);
    assert_eq!(get().unwrap_err(), UpdateError::TooLarge.into());

    // The same files with another manifest. It is signed, but it is not the one that the user
    // has agreed to.
    let payload = package.payload().unwrap();
    let mut other = release.release().clone();
    other.seq += 1;
    let other = example::package(&other, &release_key(), payload);
    files.put(&path, other.as_bytes());
    assert_eq!(get().unwrap_err(), UpdateError::HashMismatch.into());
    // The right manifest without its signature.
    let json = example::json(release.release());
    let stranger = signature(&SigningKey::from_bytes(&[9; 32]), &json);
    let other = Package::join(&json, &stranger, payload).unwrap();
    files.put(&path, other.as_bytes());
    assert_eq!(get().unwrap_err(), UpdateError::UnknownKey.into());

    // An answer of the server is final.
    files.0.lock().unwrap().clear();
    let before = server.paths().len();
    assert_eq!(get().unwrap_err(), FetchError::Server(404));
    assert_eq!(server.paths().len(), before + 1);
}

/// Where the real releases are.
#[test]
fn the_address_is_a_secure_one() {
    assert!(GITHUB.address.starts_with("https://github.com/"));
    assert!(GITHUB.address.ends_with("/releases/download"));
}
