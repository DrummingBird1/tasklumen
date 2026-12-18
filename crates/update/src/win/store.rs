//! The folder `update` in the data of the user: what this copy has seen, and the package that it has
//! downloaded.
//!
//! Every program of the user can change both. So whoever installs the package checks it again, and
//! without the other file a copy just knows as little as a new one.

use super::disk::{is_held, open, remove, save};
use crate::order::{Installed, Order, Seen};
use crate::release::{Kind, PRODUCT, Target};
use crate::verify::Verified;
use semver::Version;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tasklumen_ipc::win::error::{Context, Result};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};

const SEEN: &str = "seen";

/// More than [`Seen`] has, so a file that is too long is noticed.
const MAX_SEEN: u64 = 64;

/// The newest manifest that this copy has seen. `None`: there was none yet, or the file is damaged.
pub fn seen(folder: &Path) -> Result<Option<Seen>> {
    let file = match open(&folder.join(SEEN)) {
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) || error.is(ERROR_PATH_NOT_FOUND) => {
            return Ok(None);
        }
        file => file?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_SEEN)
        .read_to_end(&mut bytes)
        .context("read what was seen")?;
    Ok(Seen::from_bytes(&bytes))
}

/// Keeps what [`check`](super::check) has returned, also if there is nothing to install. What it
/// has refused is never kept, or a thief could use up all numbers with one release.
pub fn keep(folder: &Path, release: &Verified) -> Result<()> {
    fs::create_dir_all(folder).context("create a folder")?;
    save(&folder.join(SEEN), &Seen::of(release).to_bytes())
}

/// Where [`download`](super::download) puts the package of a release.
pub fn package(folder: &Path, release: &Verified, kind: Kind) -> PathBuf {
    folder.join(release.release().package_name(Target::THIS, kind))
}

/// Deletes the packages that are not newer than this copy, and what is left of a download that did
/// not end. For a copy whose start has settled. A package that setup is just reading goes later.
pub fn tidy(folder: &Path, installed: &Installed) -> Result<()> {
    let what = "look for old packages";
    let entries = match fs::read_dir(folder).context(what) {
        Err(error) if error.is(ERROR_PATH_NOT_FOUND) => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let path = entry.context(what)?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let goes = name.is_some_and(|name| {
            let is_newer =
                |(version, order)| version > installed.version && order > installed.order;
            name.ends_with(".part") || parse(name).is_some_and(|package| !is_newer(package))
        });
        match if goes { remove(&path) } else { Ok(()) } {
            Err(error) if is_held(&error) => {}
            result => result?,
        }
    }
    Ok(())
}

/// What the name of a package says: see
/// [`Release::package_name`](crate::release::Release::package_name).
fn parse(name: &str) -> Option<(Version, Order)> {
    let name = name.strip_prefix(PRODUCT)?.strip_prefix('-')?;
    let name = name.strip_suffix(".pkg")?;
    // The version can have a hyphen too, so this begins at the end.
    let mut parts = name.rsplitn(4, '-');
    let (epoch, seq) = parts.next()?.split_once('.')?;
    let order = Order {
        epoch: epoch.parse().ok()?,
        seq: seq.parse().ok()?,
    };
    let (_kind, _target) = (parts.next()?, parts.next()?);
    Some((parts.next()?.parse().ok()?, order))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::order::is_fresh;
    use crate::testing::example::{release, release_key, verified};

    #[test]
    fn what_was_seen_is_still_known_after_a_restart() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("data").join("update");
        assert_eq!(seen(&folder), Ok(None));
        let older = release("1.5.0", 1, 6);
        // The same version, signed again.
        let mut newer = release("1.5.0", 1, 7);
        newer.expires += 60 * 24 * 60 * 60;
        let [older, newer] = [older, newer].map(|release| verified(&release, &release_key()));
        for release in [&older, &newer] {
            keep(&folder, release).unwrap();
            let seen = seen(&folder).unwrap().unwrap();
            assert_eq!(seen, Seen::of(release));
            assert_eq!(seen.expires, release.release().expires);
        }
        // An update that the user has put off is offered again.
        let last = seen(&folder).unwrap();
        assert!(is_fresh(&newer, last.as_ref()));
        assert!(!is_fresh(&older, last.as_ref()));

        // Nobody is stuck with a damaged file.
        let bytes = fs::read(folder.join(SEEN)).unwrap();
        for damaged in [&bytes[1..], b"", &[&bytes[..], b"x"].concat()] {
            fs::write(folder.join(SEEN), damaged).unwrap();
            assert_eq!(seen(&folder), Ok(None));
        }
        keep(&folder, &newer).unwrap();
        assert_eq!(seen(&folder), Ok(last));
    }

    #[test]
    fn only_a_newer_package_stays() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let installed = Installed {
            version: "1.5.0".parse().unwrap(),
            order: Order { epoch: 2, seq: 6 },
        };
        tidy(&folder.join("missing"), &installed).unwrap();

        let name = |version, epoch, seq| {
            let release = verified(&release(version, epoch, seq), &release_key());
            package(folder, &release, Kind::Portable)
        };
        let newer = [
            name("1.6.0", 2, 7),
            name("1.6.0-beta.1", 3, 1),
            // Of somebody else.
            folder.join("tasklumen.pkg"),
            folder.join("notes.txt"),
        ];
        let older = [
            name("1.4.0", 2, 5),
            name("1.5.0", 2, 6),
            // This version, signed again. The program does not know that number.
            name("1.5.0", 2, 7),
            name("1.5.0-beta.9", 2, 4),
            // From before a change of the keys.
            name("1.6.0", 1, 9),
            folder.join("a.pkg.part"),
        ];
        for path in newer.iter().chain(&older) {
            fs::write(path, "").unwrap();
        }
        let in_use = open(&older[0]).unwrap();
        tidy(folder, &installed).unwrap();
        assert!(newer.iter().all(|path| path.exists()));
        let left = |paths: &[PathBuf]| paths.iter().filter(|path| path.exists()).count();
        assert_eq!((left(&older), older[0].exists()), (1, true));
        drop(in_use);
        tidy(folder, &installed).unwrap();
        assert_eq!(left(&older), 0);
    }
}
