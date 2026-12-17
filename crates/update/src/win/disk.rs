//! Changes in a folder of the user.
//!
//! Each one is on the disk before the next one begins. So after a power cut the folder looks as if
//! the program had ended between two of them.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::file::{create_new, open_to_read, sha256, sha256_of};
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_CORRUPT, ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION,
    ERROR_USER_MAPPED_FILE,
};
use windows::Win32::Storage::FileSystem::{
    MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

/// How long another program may keep us from a file. Antivirus programs open every new one.
const PATIENCE: Duration = Duration::from_secs(2);

const PAUSE: Duration = Duration::from_millis(50);

/// Creates a file, saves it, and reads it again as everybody else will. An error if something is
/// there.
pub(super) fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    let what = "write a file";
    step()?;
    let mut file = create_new(path, None)?;
    step()?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .context(what)?;
    drop(file);
    if hash(path)? == Some(sha256_of(bytes)?) {
        Ok(())
    } else {
        Err(WinError::new(what, ERROR_FILE_CORRUPT))
    }
}

/// Writes a file under another name first, so whoever finds it finds all of it. It takes the place
/// of an older one.
pub(super) fn save(to: &Path, bytes: &[u8]) -> Result<()> {
    let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;
    write(to, bytes, flags)
}

/// The same, but it is an error if there is an older one.
pub(super) fn save_new(to: &Path, bytes: &[u8]) -> Result<()> {
    write(to, bytes, MOVEFILE_WRITE_THROUGH)
}

fn write(to: &Path, bytes: &[u8], flags: MOVE_FILE_FLAGS) -> Result<()> {
    let part = unfinished(to);
    // Left from a power cut.
    remove(&part)?;
    let result = create(&part, bytes).and_then(|()| move_file(&part, to, flags));
    if result.is_err() {
        // The first error says more than one of this.
        let _ = remove(&part);
    }
    result
}

/// The name of a file that [`save`] has not finished.
pub(super) fn unfinished(path: &Path) -> PathBuf {
    with_end(path, ".part")
}

pub(super) fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut path: OsString = path.into();
    path.push(end);
    path.into()
}

/// Gives a file a name that nothing has. Windows allows that for a running program too.
pub(super) fn rename(from: &Path, to: &Path) -> Result<()> {
    move_file(from, to, MOVEFILE_WRITE_THROUGH)
}

fn move_file(from: &Path, to: &Path, flags: MOVE_FILE_FLAGS) -> Result<()> {
    step()?;
    let (from, to) = (Wide::new(from)?, Wide::new(to)?);
    patiently(|| {
        // SAFETY: both paths end with a 0.
        unsafe { MoveFileExW(from.pcwstr(), to.pcwstr(), flags) }.context("rename a file")
    })
}

/// Deletes a file. No error if there is none. If somebody has it open, the caller decides what
/// that means: see [`is_held`].
pub(super) fn remove(path: &Path) -> Result<()> {
    if !exists(path)? {
        return Ok(());
    }
    step()?;
    match fs::remove_file(path).context("delete a file") {
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => Ok(()),
        result => result,
    }
}

/// Also whether there is a folder or a link with this name.
pub(super) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path).context("look for a file") {
        Ok(_) => Ok(true),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Opens a file to read it. While it is open, nobody can change or delete it.
pub(super) fn open(path: &Path) -> Result<File> {
    patiently(|| open_to_read(path))
}

/// The SHA-256 of a file. `None`: there is none.
pub(super) fn hash(path: &Path) -> Result<Option<[u8; 32]>> {
    match open(path) {
        Ok(file) => sha256(&file).map(Some),
        Err(error) if error.is(ERROR_FILE_NOT_FOUND) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Windows did not touch a file because a program runs from it or has it open.
pub(super) fn is_held(error: &WinError) -> bool {
    [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_USER_MAPPED_FILE,
    ]
    .into_iter()
    .any(|code| error.is(code))
}

/// Tries again for a moment if somebody has the file open.
pub(super) fn patiently<T>(mut act: impl FnMut() -> Result<T>) -> Result<T> {
    let started = Instant::now();
    loop {
        match act() {
            Err(error) if is_held(&error) && started.elapsed() < PATIENCE => thread::sleep(PAUSE),
            result => return result,
        }
    }
}

/// Comes before every change. Here a test ends the program, or lets the change fail.
fn step() -> Result<()> {
    #[cfg(test)]
    interruption::step()?;
    Ok(())
}

#[cfg(test)]
pub(super) mod interruption {
    use super::{Result, WinError};
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use windows::Win32::Foundation::ERROR_DISK_FULL;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::win) enum Kind {
        /// Nothing happens any more.
        PowerCut,
        /// This change fails, and the next ones work again.
        Failure,
    }

    thread_local! {
        static PLAN: Cell<Option<(usize, Kind)>> = const { Cell::new(None) };
    }

    struct PowerCut;

    /// Interrupts `run` after this many changes. `None`: the power went out. Returns beside the
    /// result whether `run` came to the interruption at all.
    pub(in crate::win) fn after<T>(
        changes: usize,
        kind: Kind,
        run: impl FnOnce() -> T,
    ) -> (Option<T>, bool) {
        PLAN.set(Some((changes, kind)));
        let result = catch_unwind(AssertUnwindSafe(run));
        let happened = PLAN.take().is_none();
        match result {
            Ok(result) => (Some(result), happened),
            Err(reason) if reason.is::<PowerCut>() => (None, happened),
            Err(reason) => resume_unwind(reason),
        }
    }

    pub(super) fn step() -> Result<()> {
        match PLAN.get() {
            Some((0, kind)) => {
                PLAN.set(None);
                match kind {
                    // Without the message of a panic.
                    Kind::PowerCut => resume_unwind(Box::new(PowerCut)),
                    Kind::Failure => Err(WinError::new("the test", ERROR_DISK_FULL)),
                }
            }
            Some((left, kind)) => {
                PLAN.set(Some((left - 1, kind)));
                Ok(())
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.collect()
    }

    #[test]
    fn a_saved_file_is_whole_or_not_there() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        // Half a file from before a power cut.
        fs::write(unfinished(&path), "old and longer").unwrap();
        save_new(&path, b"one").unwrap();
        let error = save_new(&path, b"x").unwrap_err();
        assert!(error.is(ERROR_ALREADY_EXISTS), "{error}");
        save(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(names(folder.path()), ["a"]);

        for changes in 0.. {
            let run = || save(&path, b"three");
            let (result, happened) = interruption::after(changes, interruption::Kind::Failure, run);
            assert_eq!(result.unwrap().is_err(), happened);
            let content = fs::read(&path).unwrap();
            assert_eq!(content == b"two", happened, "{changes}");
            assert_eq!(names(folder.path()), ["a"]);
            if !happened {
                return;
            }
        }
    }

    #[test]
    fn nothing_takes_the_place_of_a_file_by_accident() {
        let folder = tempfile::tempdir().unwrap();
        let [one, two] = ["one", "two"].map(|name| folder.path().join(name));
        create(&one, b"one").unwrap();
        create(&two, b"two").unwrap();
        assert!(create(&one, b"x").unwrap_err().is(ERROR_FILE_EXISTS));
        assert!(rename(&one, &two).unwrap_err().is(ERROR_ALREADY_EXISTS));
        assert_eq!(fs::read(&two).unwrap(), b"two");
        remove(&two).unwrap();
        remove(&two).unwrap();
        rename(&one, &two).unwrap();
        assert_eq!(names(folder.path()), ["two"]);
        assert_eq!(hash(&one), Ok(None));
        assert_eq!(hash(&two), sha256_of(b"one").map(Some));
        assert!(hash(folder.path()).is_err());
    }

    /// As an antivirus program does with a new file.
    #[test]
    fn a_file_that_somebody_reads_is_renamed_a_moment_later() {
        let folder = tempfile::tempdir().unwrap();
        let [one, two] = ["one", "two"].map(|name| folder.path().join(name));
        create(&one, b"one").unwrap();
        let reader = open_to_read(&one).unwrap();
        let (begin, begun) = mpsc::channel();
        let other = thread::spawn(move || {
            begun.recv().unwrap();
            thread::sleep(PAUSE * 4);
            drop(reader);
        });
        begin.send(()).unwrap();
        rename(&one, &two).unwrap();
        other.join().unwrap();

        // But not for ever.
        let _reader = open_to_read(&two).unwrap();
        let error = rename(&two, &one).unwrap_err();
        assert!(is_held(&error), "{error}");
    }
}
