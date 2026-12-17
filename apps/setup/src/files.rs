//! The files of a version, and the two that have a place of their own above all versions.
//!
//! Nothing is written over a file that a program may be running, and nothing is deleted that no
//! list names. A file in use gets another name in the same folder, and only that name is deleted
//! when Windows starts the next time. Otherwise a version that is installed again before that
//! would lose its files.

use crate::list::{self, List};
use crate::problem::Problem;
use crate::system::{Doing, Kind, Question, System, is_held};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasklumen_ipc::names::file;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::file::sha256_of;
use tasklumen_update::package::{MAX_PACKAGE, PackedFile};
use windows::Win32::Foundation::ERROR_TOO_MANY_NAMES;

/// How long to wait for a file that should be free at once.
const SHORT: Duration = Duration::from_secs(5);
/// How long to wait for a program that does not let us rename its file.
const LONG: Duration = Duration::from_secs(10);
/// Between two tries.
const TICK: Duration = Duration::from_millis(250);

/// So often a file can be in use and replaced before Windows has to start again.
const MOST_ASIDE: u32 = 20;

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// What becomes of files in use when the folder of a version is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InUse {
    /// They are renamed, and go when Windows starts the next time.
    GoLater,
    /// The whole folder stays until another setup runs, because a program that runs from it may
    /// need its other files. Our own program needs none.
    Stay,
}

/// Creates the folder of a version with these files. What an interrupted setup has left there goes
/// first.
pub fn write_version<S: System>(
    system: &S,
    version: &AppVersion,
    files: &[PackedFile],
) -> Outcome<List> {
    system.doing(Doing::Copying);
    remove_version(system, version, InUse::GoLater)?;
    mend_version(system, version, files)
}

/// Compares every file of this version with these and exchanges those that differ. Programs that
/// run from them go on with the files that they have.
pub fn mend_version<S: System>(
    system: &S,
    version: &AppVersion,
    files: &[PackedFile],
) -> Outcome<List> {
    system.doing(Doing::Copying);
    let list = List::of(files)?.ok_or(Problem::BadPayload)?;
    let folder = system.install().version_folder(version);
    system.create_folder(&folder)?;
    // The list is the first file and the last to go, so it names everything else at any time.
    let text = list.to_text();
    let first = PackedFile {
        name: file::LIST,
        bytes: text.as_bytes(),
    };
    for file in [&first].into_iter().chain(files) {
        let path = folder.join(file.name);
        if system.sha256(&path)? != Some(sha256_of(file.bytes)?) {
            remove_file(system, &path)?;
            system.write_new(&path, file.bytes)?;
        }
    }
    Ok(list)
}

/// The path of a program of this version.
pub fn program<S: System>(system: &S, version: &AppVersion, name: &str) -> PathBuf {
    system.install().version_folder(version).join(name)
}

/// Starts each program of this version once. If Windows or an antivirus does not let one of them
/// run, it is better to know it now.
pub fn self_check<S: System>(system: &S, version: &AppVersion, list: &List) -> Outcome {
    let names = list.entries().iter().map(|entry| entry.name.as_str());
    for name in names.filter(|name| name.ends_with(".exe")) {
        system.self_check(&program(system, version, name))?;
    }
    Ok(())
}

/// `None`: there is no list, or a damaged one.
pub fn read_list<S: System>(system: &S, version: &AppVersion) -> Result<Option<List>> {
    let path = program(system, version, file::LIST);
    Ok(match system.kind(&path)? {
        Kind::File => List::parse(&system.read(&path, list::MAX_LENGTH)?),
        _ => None,
    })
}

/// Every file of this version is there and is the one that was installed.
pub fn check_version<S: System>(system: &S, version: &AppVersion) -> Outcome<List> {
    let folder = system.install().version_folder(version);
    let list = read_list(system, version)?;
    let list = list.ok_or_else(|| Problem::Damaged(folder.join(file::LIST)))?;
    for entry in list.entries() {
        let path = folder.join(&entry.name);
        if system.sha256(&path)? != Some(entry.sha256) {
            return Err(Problem::Damaged(path));
        }
    }
    Ok(list)
}

/// Deletes the files that the list of this version names, and then the folder. Returns whether it
/// is gone.
pub fn remove_version<S: System>(system: &S, version: &AppVersion, in_use: InUse) -> Outcome<bool> {
    let folder = system.install().version_folder(version);
    match system.kind(&folder)? {
        Kind::Nothing => return Ok(true),
        Kind::Folder => {}
        Kind::File | Kind::Other => return Err(Problem::NotOurs(folder)),
    }
    // Without a list nobody knows what is ours. Then everything stays.
    let list = read_list(system, version)?;
    let names = list.iter().flat_map(List::entries);
    let mut paths: Vec<PathBuf> = names.map(|entry| folder.join(&entry.name)).collect();
    // Our own program comes last. Until then the user can start it again.
    paths.sort_by_key(|path| path == system.own_image());
    if in_use == InUse::Stay {
        for path in paths.iter().filter(|path| *path != system.own_image()) {
            if system.is_in_use(path)? {
                return Ok(false);
            }
        }
    }
    for path in &paths {
        remove_file(system, path)?;
    }
    remove_file(system, &folder.join(file::LIST))?;
    remove_folder(system, &folder)
}

/// Every version that setup has put there, whole or not.
pub fn versions<S: System>(system: &S) -> Result<Vec<AppVersion>> {
    let folders = system.folders(system.install().folder())?;
    Ok(folders
        .iter()
        .filter_map(|name| AppVersion::of_folder(name))
        .collect())
}

/// Removes all versions but this one, if nothing runs from them. What cannot be removed now stays
/// for the next setup, so this is no error.
pub fn remove_others<S: System>(system: &S, version: &AppVersion) {
    for other in versions(system).unwrap_or_default() {
        if other != *version {
            let _ = remove_version(system, &other, InUse::Stay);
        }
    }
    for name in [file::LAUNCHER, file::CLI] {
        let _ = remove_asides(system, &system.install().folder().join(name));
    }
}

/// Deletes an empty folder, now or when Windows starts the next time.
pub fn remove_folder<S: System>(system: &S, folder: &Path) -> Outcome<bool> {
    if system.remove_folder(folder)? {
        return Ok(true);
    }
    system.at_restart(folder, None)?;
    Ok(false)
}

/// Deletes a file, or gives it another name if it is in use, and with it what earlier setups could
/// not delete.
pub fn remove_file<S: System>(system: &S, path: &Path) -> Outcome {
    remove_asides(system, path)?;
    match system.remove(path) {
        Err(error) if is_held(&error) => put_aside(system, path),
        result => Ok(result?),
    }
}

/// The names that a file in use can get, such as `tl.exe.1.old`.
fn asides(path: &Path) -> impl Iterator<Item = PathBuf> {
    (1..=MOST_ASIDE).map(|number| with_ending(path, &format!("{number}.old")))
}

fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(ending);
    name.into()
}

fn remove_asides<S: System>(system: &S, path: &Path) -> Result<()> {
    for aside in asides(path) {
        match system.remove(&aside) {
            // An earlier setup may have been stopped before it could tell Windows.
            Err(error) if is_held(&error) => system.at_restart(&aside, None)?,
            result => result?,
        }
    }
    Ok(())
}

/// Renames a file that is in use. Its old name is free afterwards.
fn put_aside<S: System>(system: &S, path: &Path) -> Outcome {
    let mut free = None;
    for aside in asides(path) {
        if system.kind(&aside)? == Kind::Nothing {
            free = Some(aside);
            break;
        }
    }
    let Some(aside) = free else {
        // Only the next start of Windows helps.
        return Err(WinError::new("rename a file in use", ERROR_TOO_MANY_NAMES).into());
    };
    while let Err(error) = try_for(system, LONG, || system.rename(path, &aside)) {
        if !is_held(&error) {
            return Err(error.into());
        }
        // Whoever reads a file can forbid us even this, and every user can read it.
        let programs = system.holders(path);
        if !system.ask(Question::HeldOpen(path, &programs)) {
            return Err(Problem::HeldOpen(path.to_owned(), programs));
        }
    }
    system.at_restart(&aside, None)?;
    Ok(())
}

/// Tries again while the file is in use, but not longer than this.
fn try_for<S: System>(system: &S, time: Duration, act: impl Fn() -> Result<()>) -> Result<()> {
    let mut waited = Duration::ZERO;
    loop {
        match act() {
            Err(error) if is_held(&error) && waited < time => system.pause(TICK),
            result => return result,
        }
        waited = waited.saturating_add(TICK);
    }
}

/// The launcher and the shim: where they stand, and their names in the folder of a version.
pub fn stable<S: System>(system: &S) -> [(PathBuf, &'static str); 2] {
    let folder = system.install().folder();
    [
        (folder.join(file::LAUNCHER), file::LAUNCHER),
        (folder.join(file::CLI), file::SHIM),
    ]
}

/// The name of a new launcher or shim until it is in its place.
pub fn new_name(target: &Path, version: &AppVersion) -> PathBuf {
    target.with_extension(format!("{version}.new"))
}

/// Puts the launcher or the shim of `version` in its place above all versions. `other` is the
/// version from which or to which setup goes.
///
/// At every moment either a whole file has that name, or Windows puts one there at its next start
/// before anybody signs in.
pub fn exchange<S: System>(
    system: &S,
    (target, name): &(PathBuf, &str),
    version: &AppVersion,
    other: Option<&AppVersion>,
) -> Outcome {
    // This also disarms what an interrupted exchange has told Windows to do.
    for version in other.into_iter().chain([version]) {
        system.remove(&new_name(target, version))?;
    }
    let source = program(system, version, name);
    let list = read_list(system, version)?;
    let entry = list.as_ref().and_then(|list| list.entry(name));
    let entry = entry.ok_or_else(|| Problem::Damaged(source.clone()))?;
    if system.sha256(target)? == Some(entry.sha256) {
        return Ok(());
    }
    // Read only once, so what was checked is what is written.
    let most = u64::try_from(MAX_PACKAGE).unwrap_or(u64::MAX);
    let bytes = match system.kind(&source)? {
        Kind::File => system.read(&source, most)?,
        _ => Vec::new(),
    };
    if sha256_of(&bytes)? != entry.sha256 {
        return Err(Problem::Damaged(source));
    }
    let new = new_name(target, version);
    system.write_new(&new, &bytes)?;
    match try_for(system, SHORT, || system.replace(&new, target)) {
        Err(error) if is_held(&error) => {
            system.at_restart(&new, Some(target))?;
            put_aside(system, target)?;
            system.rename(&new, target)?;
        }
        result => result?,
    }
    Ok(())
}
