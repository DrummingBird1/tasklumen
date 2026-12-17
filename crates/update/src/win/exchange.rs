//! A new version in the folder of the old one, for copies that belong to the user. There is no
//! setup beside them, so the app changes its own files while it runs, and so does setup when it
//! installs over a per-user copy.
//!
//! 1. [`Exchange::new`] gives the new files their names.
//! 2. The app saves, closes its history and gives up its place as the one Tasklumen.
//! 3. [`prove`](super::proof::prove) starts the new version and waits until it works. If it does
//!    not, [`end`](super::proof::end) ends it and [`Exchange::undo`] brings the old files back.
//! 4. If it does, the old app ends. The next start calls [`tidy`].
//!
//! The order of the changes keeps a program that starts in the folder at every moment, except
//! between the two new names of the app itself. Whoever has bad luck there finds the old app beside
//! it, as `tasklumen.exe.old`.
//!
//! A list in the folder says what is being exchanged. It is the first file that is written and the
//! last one that goes, so after a power cut the next start knows what to do. The program that makes
//! the exchange keeps it open until it has decided which version stays.

#[cfg(test)]
mod tests;

use super::copy::is_from_scoop;
use super::disk::{
    create, exists, hash, is_held, open, patiently, remove, rename, save_new, unfinished, with_end,
};
use crate::package::{MAX_FILES, PackedFile, is_file_name};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use tasklumen_ipc::names::file::{APP, PORTABLE};
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::file::sha256_of;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_CORRUPT, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SUPPORTED, ERROR_SHARING_VIOLATION,
};

const WHAT: &str = "exchange the files of the app";

/// The list of what is being exchanged. Another version than the one that has written it may read
/// it, so a field may be added to [`Entry`], but none may change.
const LIST: &str = "tasklumen.exchange";

/// More than the longest list has.
const MAX_LIST: u64 = 64 * 1024;

const OLD: &str = ".old";
const NEW: &str = ".new";

/// The new files have their names. The old ones are still there, as `<name>.old`, until a later
/// start of the app calls [`tidy`]. Whoever has this has not decided yet: [`undo`](Self::undo)
/// brings the old version back, and dropping it keeps the new one.
#[derive(Debug)]
#[must_use = "the old version must come back if the new one does not work"]
pub struct Exchange {
    folder: PathBuf,
    /// The app is the last one.
    entries: Vec<Entry>,
    /// While it is open, nobody else can tidy up.
    list: Option<File>,
}

/// One file that is not the same in both versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    name: String,
    /// `None`: only the new version has this file.
    old: Option<Sha256>,
    new: Sha256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Sha256(#[serde(with = "crate::release::hex")] [u8; 32]);

/// What has the name of an [`Entry`] now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Now {
    Nothing,
    Old,
    New,
    /// Somebody else has put it there.
    Foreign,
}

impl Exchange {
    /// Writes every file beside the old one, as `<name>.new`, and reads it back. Then they change
    /// their names one by one, and the app is the last. Programs that run meanwhile go on with
    /// their old files. After an error the folder is as it was. If even that fails, [`tidy`] does
    /// it at a later start.
    ///
    /// The files come from a [`Payload`](crate::package::Payload). Setup leaves out those that
    /// only an installed copy needs. It is an error if a program still uses an old file from the
    /// exchange before, if somebody has made one of the files read-only, and in a folder of Scoop.
    ///
    /// Not for a program with administrator rights: the folder belongs to the user, so any of his
    /// programs could lead it somewhere else.
    pub fn new(folder: &Path, files: &[PackedFile]) -> Result<Self> {
        let names = files.iter().all(|file| is_allowed(file.name));
        let app = files.iter().any(|file| file.name == APP);
        if !names || !app || files.len() > MAX_FILES {
            return Err(WinError::new(WHAT, ERROR_INVALID_PARAMETER));
        }
        if is_from_scoop(folder)? {
            return Err(WinError::new(WHAT, ERROR_NOT_SUPPORTED));
        }
        tidy(folder)?;
        if exists(&folder.join(LIST))? {
            return Err(WinError::new(WHAT, ERROR_SHARING_VIOLATION));
        }
        let mut files: Vec<_> = files.iter().collect();
        files.sort_by_key(|file| file.name == APP);
        let (mut entries, mut contents) = (Vec::new(), Vec::new());
        for file in files {
            let path = folder.join(file.name);
            let (old, new) = (hash(&path)?.map(Sha256), Sha256(sha256_of(file.bytes)?));
            // Nobody could tell them apart later.
            if old == Some(new) {
                continue;
            }
            // Whether it runs does not matter yet, only that Windows tells us. If it does not, as
            // for a file that is read-only, nobody could ever tidy up afterwards.
            is_in_use(&path)?;
            for end in [OLD, NEW] {
                if exists(&with_end(&path, end))? {
                    return Err(WinError::new(WHAT, ERROR_ALREADY_EXISTS));
                }
            }
            let name = file.name.to_owned();
            entries.push(Entry { name, old, new });
            contents.push(file.bytes);
        }
        let mut exchange = Self {
            folder: folder.to_owned(),
            entries,
            list: None,
        };
        if exchange.entries.is_empty() {
            return Ok(exchange);
        }
        let list = serde_json::to_vec(&exchange.entries)
            .map_err(|_| WinError::new(WHAT, ERROR_INVALID_PARAMETER))?;
        // An error if somebody else has begun meanwhile.
        save_new(&folder.join(LIST), &list)?;
        match exchange.run(&contents) {
            Ok(()) => Ok(exchange),
            Err(error) => {
                // The first error says more than one of this.
                let _ = exchange.undo();
                Err(error)
            }
        }
    }

    fn run(&mut self, contents: &[&[u8]]) -> Result<()> {
        self.list = Some(open(&self.folder.join(LIST))?);
        let files = || {
            let entries = self.entries.iter();
            entries.map(|entry| (entry, self.folder.join(&entry.name)))
        };
        for ((_, path), bytes) in files().zip(contents) {
            create(&with_end(&path, NEW), bytes)?;
        }
        for (entry, path) in files() {
            if entry.old.is_some() {
                rename(&path, &with_end(&path, OLD))?;
            }
            rename(&with_end(&path, NEW), &path)?;
        }
        Ok(())
    }

    /// Puts the old files back. The app of the new version should have ended. If it still runs, its
    /// file stays until a later start.
    pub fn undo(self) -> Result<()> {
        if self.entries.is_empty() {
            return Ok(());
        }
        // Or nobody could delete it.
        drop(self.list);
        put_back(&self.folder, &self.entries)?;
        clean(&self.folder, &self.entries)
    }
}

/// Every copy of this kind calls it when its start has settled. If the exchange was complete, what
/// is left of the old version goes. If it was interrupted, the old files come back, and the next
/// start is the old version again.
///
/// It does nothing while the exchange [is unfinished](is_unfinished). A file that another program
/// of the old version still uses goes at a later start.
pub fn tidy(folder: &Path) -> Result<()> {
    if is_unfinished(folder)? {
        return Ok(());
    }
    let Some(entries) = read_list(folder)? else {
        // Left from a power cut while the list was written. Nothing else had changed then.
        return remove(&unfinished(&folder.join(LIST)));
    };
    if !is_complete(folder, &entries)? {
        put_back(folder, &entries)?;
    }
    clean(folder, &entries)
}

/// Whether the old version may come back: the old app still runs, or setup has not decided yet.
/// Until then nobody may turn the settings or the history into something that the old version could
/// not read. For the installed copy see [`tasklumen_ipc::win::install::is_unfinished`].
pub fn is_unfinished(folder: &Path) -> Result<bool> {
    let old_app = with_end(&folder.join(APP), OLD);
    Ok(is_in_use(&folder.join(LIST))? || is_in_use(&old_app)?)
}

/// Windows lets nobody write to the file of a running program, nor to one that is open as
/// [`Exchange::list`] is.
fn is_in_use(path: &Path) -> Result<bool> {
    match OpenOptions::new().write(true).open(path).context(WHAT) {
        Err(error) if error.is(ERROR_SHARING_VIOLATION) => Ok(true),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => Ok(false),
        result => result.map(|_| false),
    }
}

/// Whether the files that have their names now stay.
fn is_complete(folder: &Path, entries: &[Entry]) -> Result<bool> {
    let mut all = true;
    for entry in entries {
        let (now, has_old) = look(folder, entry)?;
        all &= now == Now::New;
        match now {
            // The old app is gone, so the others must not come back either.
            Now::New if entry.name == APP && !has_old => return Ok(true),
            // The user has unpacked a version of his choice over an exchange that did not end.
            Now::Foreign if entry.name == APP => return Ok(true),
            _ => {}
        }
    }
    Ok(all)
}

/// Gives the old files their names back. The app is the first one: from then on the folder belongs
/// to the old version, and the others follow. After an interruption it can begin again.
fn put_back(folder: &Path, entries: &[Entry]) -> Result<()> {
    for entry in entries.iter().rev() {
        let path = folder.join(&entry.name);
        let (old, new) = (with_end(&path, OLD), with_end(&path, NEW));
        let (now, has_old) = look(folder, entry)?;
        let goes = match now {
            Now::New => has_old || entry.old.is_none(),
            Now::Foreign => has_old,
            Now::Old | Now::Nothing => false,
        };
        if goes {
            // It may still be running, and then it cannot be deleted.
            remove(&new)?;
            rename(&path, &new)?;
        }
        if has_old && (goes || now == Now::Nothing) {
            rename(&old, &path)?;
        }
    }
    Ok(())
}

/// Deletes what is left beside the files that stay, and then the list. The old app is the first
/// one: see [`is_complete`].
fn clean(folder: &Path, entries: &[Entry]) -> Result<()> {
    let mut is_done = true;
    for entry in entries.iter().rev() {
        let path = folder.join(&entry.name);
        for end in [OLD, NEW] {
            match remove(&with_end(&path, end)) {
                Err(error) if is_held(&error) => is_done = false,
                result => result?,
            }
        }
    }
    if is_done {
        patiently(|| remove(&folder.join(LIST)))?;
    }
    Ok(())
}

/// What has the name of this file, and whether the old one is beside it.
fn look(folder: &Path, entry: &Entry) -> Result<(Now, bool)> {
    let path = folder.join(&entry.name);
    let now = match hash(&path)?.map(Sha256) {
        None => Now::Nothing,
        Some(hash) if hash == entry.new => Now::New,
        hash if hash == entry.old => Now::Old,
        Some(_) => Now::Foreign,
    };
    Ok((now, exists(&with_end(&path, OLD))?))
}

/// `None`: nothing is being exchanged.
fn read_list(folder: &Path) -> Result<Option<Vec<Entry>>> {
    let what = "read what was being exchanged";
    let file = match open(&folder.join(LIST)) {
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => return Ok(None),
        file => file?,
    };
    let mut list = Vec::new();
    file.take(MAX_LIST).read_to_end(&mut list).context(what)?;
    let entries: Option<Vec<Entry>> = serde_json::from_slice(&list).ok();
    // Nobody but us writes it, and never half of it. So there is nothing to repair here.
    let entries = entries.filter(|entries| {
        let names = entries.iter().all(|entry| is_allowed(&entry.name));
        names && entries.len() <= MAX_FILES
    });
    let mut entries = entries.ok_or(WinError::new(what, ERROR_FILE_CORRUPT))?;
    entries.sort_by_key(|entry| entry.name == APP);
    Ok(Some(entries))
}

/// Whether a file with this name can be exchanged. With one of the others a per-user copy would
/// become a portable one, or two files would have the same name for a while.
fn is_allowed(name: &str) -> bool {
    is_file_name(name)
        && ![PORTABLE, LIST].contains(&name)
        && ![OLD, NEW].iter().any(|end| name.ends_with(end))
}
