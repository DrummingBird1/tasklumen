//! Asks GitHub for the newest release and gets its package.
//!
//! Each [`Channel`] has a folder there whose address never changes. It has `release.json`,
//! `release.sig`, the packages, and after the first release of the recovery key also
//! `recovery.json` and `recovery.sig`. A stable release also becomes the newest one of the beta
//! channel, with its packages in its own folder.

use super::disk::save;
use super::http;
use crate::UpdateError;
use crate::order::{Installed, Offer, Seen, is_fresh, judge};
use crate::package::{MAX_PACKAGE, Package};
use crate::release::{Channel, KeyId, Kind, Target};
use crate::verify::{
    KEYS, KeyRole, MAX_MANIFEST, Sig, SignedRelease, Verified, is_accepted_with, verify_with,
};
use std::fmt;
use std::path::Path;
use std::time::Duration;
use tasklumen_ipc::win::error::WinError;

/// What a copy of Tasklumen knows before it asks for a new version.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    /// What the user wants. With [`Channel::Stable`] he never gets a beta version.
    pub channel: Channel,
    pub installed: &'a Installed,
    pub seen: Option<&'a Seen>,
    pub revoked: &'a [KeyId],
}

/// Asks the server for the newest release that this program can use. The app does this on a thread
/// of its own, and only if the user has allowed it. If the answer is good, whatever the [`Offer`]
/// is, the app [keeps](super::store::keep) it as [`Seen`].
pub fn check(known: Known, now: i64) -> Result<(Verified, Offer), FetchError> {
    GITHUB.check(known, now)
}

/// Downloads the package of a release and checks it. `progress` gets the bytes so far and all
/// bytes, and returns whether to go on. The file `to` appears when everything is right, and then
/// takes the place of an older one.
pub fn download(
    release: &Verified,
    kind: Kind,
    to: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<(), FetchError> {
    let package = GITHUB.package(release, kind, progress)?;
    Ok(save(to, package.as_bytes())?)
}

/// Why there is no new version or no package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// `progress` said so.
    Cancelled,
    /// The server answered, but not with the file. This is the number of HTTP.
    Server(u16),
    /// The network or the disk.
    Windows(WinError),
    Release(UpdateError),
}

impl From<WinError> for FetchError {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl From<UpdateError> for FetchError {
    fn from(error: UpdateError) -> Self {
        Self::Release(error)
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Server(status) => write!(f, "the server answered with {status}"),
            Self::Windows(error) => error.fmt(f),
            Self::Release(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FetchError {}

/// For one of the small files.
const FILE_TIME: Duration = Duration::from_secs(60);

/// For a package. The largest one gets through a line of half a megabit per second.
const PACKAGE_TIME: Duration = Duration::from_secs(60 * 60);

/// The most bytes of `release.sig`.
const MAX_SIG: usize = 4 * Sig::SIZE;

/// Where the releases are, and the keys that count for them.
struct Server<'a> {
    address: &'a str,
    keys: &'a [(KeyRole, [u8; 32])],
}

const GITHUB: Server = Server {
    address: concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/download"),
    keys: KEYS,
};

impl Server<'_> {
    fn check(&self, known: Known, now: i64) -> Result<(Verified, Offer), FetchError> {
        if self.keys.is_empty() {
            // No answer could be accepted, so nobody asks.
            return Err(UpdateError::NoKeys.into());
        }
        let release = match self.manifest("release", known) {
            // It is signed for newer programs than this one. The last release of the recovery key
            // is the way to them.
            Err(FetchError::Release(
                reason @ (UpdateError::UnknownKey | UpdateError::RevokedKey),
            )) => {
                self.manifest("recovery", known)
                    .map_err(|error| match error {
                        // There has never been one.
                        FetchError::Server(404) => reason.into(),
                        error => error,
                    })?
            }
            answer => answer?,
        };
        if known.channel == Channel::Stable && release.release().channel != Channel::Stable {
            return Err(UpdateError::WrongChannel.into());
        }
        if let Some(seen) = known.seen.filter(|seen| !is_fresh(&release, Some(seen))) {
            let (seen, got) = (seen.order, release.release().order());
            return Err(UpdateError::Stale { seen, got }.into());
        }
        let offer = judge(&release, known.installed, now)?;
        Ok((release, offer))
    }

    fn manifest(&self, name: &str, known: Known) -> Result<Verified, FetchError> {
        let file = |end: &str, limit| {
            let url = format!("{}/{}/{name}.{end}", self.address, known.channel);
            http::get(&url, limit, FILE_TIME, &mut |_| true)
        };
        let (json, sig) = (file("json", MAX_MANIFEST)?, file("sig", MAX_SIG)?);
        let signed = SignedRelease::new(&json, &sig)?;
        Ok(verify_with(&signed, self.keys, known.revoked)?)
    }

    /// Reads a package into memory and checks it as setup will do it again.
    fn package(
        &self,
        release: &Verified,
        kind: Kind,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<Package, FetchError> {
        let signed = release.release();
        let artifact = signed.artifact(Target::THIS, kind);
        let size = artifact.ok_or(UpdateError::WrongTarget)?.size;
        let name = signed.package_name(Target::THIS, kind);
        let url = format!("{}/{}/{name}", self.address, signed.channel);
        // The parts before the payload are small, so nobody misses them in the numbers.
        let limit = usize::try_from(size)
            .unwrap_or(usize::MAX)
            .saturating_add(Package::HEADER + MAX_MANIFEST + MAX_SIG)
            .min(MAX_PACKAGE);
        let mut get = || {
            let bytes = http::get(&url, limit, PACKAGE_TIME, &mut |bytes| {
                progress(u64::try_from(bytes).unwrap_or(size).min(size), size)
            })?;
            let package = Package::parse(bytes)?;
            self.belongs_to(&package, release, kind)?;
            Ok(package)
        };
        match get() {
            // Something on the way has damaged it. That may be over by now.
            Err(FetchError::Release(_)) => get(),
            result => result,
        }
    }

    /// Whether the package has exactly this manifest and the files that it means.
    fn belongs_to(
        &self,
        package: &Package,
        release: &Verified,
        kind: Kind,
    ) -> Result<(), UpdateError> {
        let signed = package.signed()?;
        if !release.is_made_from(signed.bytes) {
            return Err(UpdateError::HashMismatch);
        }
        // Setup reads these signatures and not those of the files on the server.
        is_accepted_with(self.keys, &signed)?;
        release.payload(package, kind)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
