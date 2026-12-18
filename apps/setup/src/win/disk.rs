//! The files of the installation.
//!
//! Normal users can change nothing in its folder. Links are not followed all the same: whoever was
//! administrator here before us can have made one by mistake, and what is deleted here is deleted
//! for everybody.

use crate::problem::Problem;
use crate::system::{Kind, is_held};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::file::{self, create_new, open_to_read, sha256_of};
use tasklumen_ipc::win::handle::raw;
use tasklumen_ipc::win::registry::{Hive, Registry};
use tasklumen_ipc::win::sd::{self, LocalSd};
use tasklumen_ipc::win::sid::Sid;
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_DIR_NOT_EMPTY, ERROR_DIRECTORY_NOT_SUPPORTED, ERROR_FILE_CORRUPT,
    ERROR_FILE_NOT_FOUND, ERROR_FILE_TOO_LARGE, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION,
};
use windows::Win32::Security::Authorization::SE_FILE_OBJECT;
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetKernelObjectSecurity,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
    FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
    FileDispositionInfoEx, MOVE_FILE_FLAGS, MOVEFILE_DELAY_UNTIL_REBOOT, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, READ_CONTROL, SetFileInformationByHandle, WRITE_DAC,
};
use windows::core::PCWSTR;

/// How long another program may keep us from a file. Antivirus programs open every new one.
const PATIENCE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(50);

/// Whoever may own our folder. A normal user cannot give something to one of them.
const OWNERS: [Sid; 3] = [Sid::SYSTEM, Sid::ADMINISTRATORS, Sid::TRUSTED_INSTALLER];

/// Here Windows keeps the list of what it does at its next start.
const SESSION_MANAGER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager";

const EVERYBODY: u32 = FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0;

pub fn kind(path: &Path) -> Result<Kind> {
    match fs::symlink_metadata(path).context("look for a file") {
        Ok(found) => Ok(kind_of(&found)),
        Err(error) if is_missing(&error) => Ok(Kind::Nothing),
        Err(error) => Err(error),
    }
}

fn kind_of(found: &Metadata) -> Kind {
    let attributes = found.file_attributes();
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        Kind::Other
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        Kind::Folder
    } else {
        Kind::File
    }
}

fn is_missing(error: &WinError) -> bool {
    error.is(ERROR_FILE_NOT_FOUND) || error.is(ERROR_PATH_NOT_FOUND)
}

/// Creates a folder that has this access list from its first moment. One that is there already
/// must belong to this PC and not to a user, and gets the same list.
pub fn create_folder(path: &Path, access: &LocalSd) -> std::result::Result<(), Problem> {
    create_or_take(path, access, &OWNERS)
}

fn create_or_take(
    path: &Path,
    access: &LocalSd,
    owners: &[Sid],
) -> std::result::Result<(), Problem> {
    let wide = Wide::new(path)?;
    let attributes = std::ptr::from_ref(access.attributes());
    // SAFETY: the path ends with a 0, and the access list outlives the call.
    let created = unsafe { CreateDirectoryW(wide.pcwstr(), Some(attributes)) };
    match created.context("create a folder") {
        Err(error) if error.is(ERROR_ALREADY_EXISTS) => {}
        result => return Ok(result?),
    }

    let what = "open a folder";
    let folder = OpenOptions::new()
        .access_mode((FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC).0)
        .share_mode(EVERYBODY)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
        .context(what)?;
    // From here on it is always the same folder, whatever happens to its name.
    let is_folder = kind_of(&folder.metadata().context(what)?) == Kind::Folder;
    if !is_folder || !owners.contains(&sd::owner(&folder, SE_FILE_OBJECT)?) {
        return Err(Problem::NotOurs(path.to_owned()));
    }
    let parts = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: the folder is open with the right to do this, and the descriptor outlives the call.
    unsafe { SetKernelObjectSecurity(raw(&folder), parts, access.psd()) }
        .context("say who may change a folder")?;
    Ok(())
}

pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let what = "write a file";
    // It gets its access list from its folder.
    let mut file = create_new(path, None)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .context(what)?;
    drop(file);
    if sha256(path)? == Some(sha256_of(bytes)?) {
        Ok(())
    } else {
        Err(WinError::new(what, ERROR_FILE_CORRUPT))
    }
}

pub fn read(path: &Path, most: u64) -> Result<Vec<u8>> {
    let what = "read a file";
    let file = patiently(|| open_to_read(path))?;
    if file.metadata().context(what)?.len() > most {
        return Err(WinError::new(what, ERROR_FILE_TOO_LARGE));
    }
    let mut bytes = Vec::new();
    file.take(most).read_to_end(&mut bytes).context(what)?;
    Ok(bytes)
}

/// `None` also for a file whose access list does not come from its folder alone. Somebody has
/// changed who may write it, so it is not the file that setup has written, and setup writes it
/// again. A folder that setup takes over gets a new list, but the files in it keep theirs.
pub fn sha256(path: &Path) -> Result<Option<[u8; 32]>> {
    match patiently(|| open_to_read(path)) {
        Ok(file) if is_inherited_only(&sd::describe(&file, SE_FILE_OBJECT)?) => {
            file::sha256(&file).map(Some)
        }
        Ok(_) => Ok(None),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether every entry of the access list, in the spelling of Windows, comes from the folder: the
/// list is not protected, and each entry has the flag `ID`. A list that lets everybody do
/// everything is not.
fn is_inherited_only(sddl: &str) -> bool {
    let Some((_, after)) = sddl.split_once("D:") else {
        return false;
    };
    // The label follows the access list.
    let list = after.split("S:").next().unwrap_or_default();
    let (flags, entries) = list.split_once('(').unwrap_or((list, ""));
    if flags.contains('P') || flags.contains("NO_ACCESS_CONTROL") {
        return false;
    }
    entries.split('(').all(|entry| {
        entry
            .split(';')
            .nth(1)
            .is_some_and(|flags| flags.contains("ID"))
    })
}

pub fn replace(from: &Path, to: &Path) -> Result<()> {
    let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;
    move_file("replace a file", from, Some(to), flags)
}

pub fn rename(from: &Path, to: &Path) -> Result<()> {
    move_file("rename a file", from, Some(to), MOVEFILE_WRITE_THROUGH)
}

pub fn at_restart(from: &Path, to: Option<&Path>) -> Result<()> {
    let flags = match to {
        Some(_) => MOVEFILE_DELAY_UNTIL_REBOOT | MOVEFILE_REPLACE_EXISTING,
        None => MOVEFILE_DELAY_UNTIL_REBOOT,
    };
    move_file("plan a change for the next start", from, to, flags)?;
    // Whoever calls this relies on it, also if the power goes a moment later.
    Hive::machine().flush(SESSION_MANAGER)
}

fn move_file(
    what: &'static str,
    from: &Path,
    to: Option<&Path>,
    flags: MOVE_FILE_FLAGS,
) -> Result<()> {
    let from = Wide::new(from)?;
    let to = to.map(Wide::new).transpose()?;
    let to = to.as_ref().map_or(PCWSTR::null(), Wide::pcwstr);
    // SAFETY: both paths end with a 0. Null stands for "delete it", and only `at_restart` uses it,
    // with the flag that allows it.
    unsafe { MoveFileExW(from.pcwstr(), to, flags) }.context(what)
}

pub fn remove(path: &Path) -> Result<()> {
    let what = "delete a file";
    let found = match fs::symlink_metadata(path).context(what) {
        Err(error) if is_missing(&error) => return Ok(()),
        found => found?,
    };
    let is_folder = found.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    match (is_folder, kind_of(&found)) {
        (false, _) => patiently(|| fs::remove_file(path).context(what)),
        // A link to a folder. Only the link goes.
        (true, Kind::Other) => fs::remove_dir(path).context(what),
        (true, _) => Err(WinError::new(what, ERROR_DIRECTORY_NOT_SUPPORTED)),
    }
}

pub fn remove_folder(path: &Path) -> Result<bool> {
    match fs::remove_dir(path).context("delete a folder") {
        Ok(()) => Ok(true),
        Err(error) if is_missing(&error) => Ok(true),
        // There is still something in it, or somebody has it open.
        Err(error) if error.is(ERROR_DIR_NOT_EMPTY) || is_held(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn is_in_use(path: &Path) -> Result<bool> {
    // Windows lets nobody write to the file of a running program.
    let file = OpenOptions::new()
        .access_mode(FILE_WRITE_DATA.0)
        .share_mode(EVERYBODY)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .context("see whether a file is in use");
    match file {
        Ok(_) => Ok(false),
        Err(error) if is_missing(&error) => Ok(false),
        Err(error) if is_held(&error) => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn folders(path: &Path) -> Result<Vec<String>> {
    let what = "list the folders of Tasklumen";
    let mut names = Vec::new();
    for entry in fs::read_dir(path).context(what)? {
        let entry = entry.context(what)?;
        // Our names are plain text. Another one is not ours.
        if kind_of(&entry.metadata().context(what)?) == Kind::Folder
            && let Ok(name) = entry.file_name().into_string()
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// Deletes a file that we have open with the right to do so. Nobody can open it before that.
pub fn delete_open(file: File) -> Result<()> {
    let flags = FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0;
    let how = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(flags),
    };
    // SAFETY: the file is open during the call. The structure belongs to this class and outlives
    // the call.
    unsafe {
        SetFileInformationByHandle(
            raw(&file),
            FileDispositionInfoEx,
            (&raw const how).cast(),
            size_of_val(&how) as u32,
        )
    }
    .context("delete an open file")
}

/// Tries again while somebody has the file open. A running program gives another error, and that
/// one does not go away so soon.
fn patiently<T>(act: impl Fn() -> Result<T>) -> Result<T> {
    let started = Instant::now();
    loop {
        match act() {
            Err(error) if error.is(ERROR_SHARING_VIOLATION) && started.elapsed() < PATIENCE => {
                thread::sleep(PAUSE);
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing::{end, running};
    use std::io;
    use std::path::PathBuf;
    use std::process::Command;
    use tasklumen_ipc::win::token::Token;
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

    fn user() -> Sid {
        Token::of_this_process().unwrap().facts().unwrap().user
    }

    fn mine() -> LocalSd {
        LocalSd::new(&format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{})", user())).unwrap()
    }

    /// The kind of link that every user can make.
    fn link(from: &Path, to: &Path) {
        let made = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .args([from, to])
            .output()
            .unwrap();
        assert!(made.status.success());
    }

    fn place(folder: &tempfile::TempDir) -> impl Fn(&str) -> PathBuf {
        |name| folder.path().join(name)
    }

    #[test]
    fn a_folder_of_a_user_is_not_used() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        fs::create_dir(place("planted")).unwrap();
        let folder = place("planted");
        let refused = create_or_take(&folder, &mine(), &OWNERS);
        // Whoever has administrator rights creates folders for the whole group.
        if sd::owner(&file::open_to_look(&folder).unwrap(), SE_FILE_OBJECT) == Ok(user()) {
            assert_eq!(refused, Err(Problem::NotOurs(folder)));
        }

        // A link is refused although its target would be all right.
        let (target, trap) = (place("target"), place("trap"));
        create_or_take(&target, &mine(), &OWNERS).unwrap();
        link(&trap, &target);
        let owners = [user(), Sid::ADMINISTRATORS];
        let refused = create_or_take(&trap, &mine(), &owners);
        assert_eq!(refused, Err(Problem::NotOurs(trap)));
        // And so is a file.
        fs::write(place("file"), "").unwrap();
        let refused = create_or_take(&place("file"), &mine(), &owners);
        assert_eq!(refused, Err(Problem::NotOurs(place("file"))));
    }

    #[test]
    fn a_folder_gets_our_access_list() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        fs::create_dir(place("old")).unwrap();
        let wanted = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{})", user());
        let owners = [user(), Sid::ADMINISTRATORS];
        for name in ["new", "old"] {
            create_or_take(&place(name), &mine(), &owners).unwrap();
            let found = sd::describe(&file::open_to_look(&place(name)).unwrap(), SE_FILE_OBJECT);
            assert!(found.is_err(), "we have asked for too little");
            let folder = OpenOptions::new()
                .access_mode(READ_CONTROL.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(place(name))
                .unwrap();
            let found = sd::describe(&folder, SE_FILE_OBJECT).unwrap();
            assert!(found.ends_with(&wanted), "{name}: {found}");
        }
    }

    /// The fake PC of the other tests refuses the same things for the same reasons.
    #[test]
    fn a_running_program_can_only_be_renamed() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        let (program, new) = (place("program.exe"), place("new.exe"));
        let child = running(&program);
        write_new(&new, b"new").unwrap();
        let started = Instant::now();
        for result in [remove(&program), replace(&new, &program)] {
            let error = result.unwrap_err();
            assert!(error.is(ERROR_ACCESS_DENIED) && is_held(&error), "{error}");
        }
        assert!(started.elapsed() < PATIENCE, "waiting does not help here");
        assert_eq!(is_in_use(&program), Ok(true));
        assert!(sha256(&program).unwrap().is_some());

        rename(&program, &place("program.exe.1.old")).unwrap();
        rename(&new, &program).unwrap();
        assert_eq!(read(&program, 3).unwrap(), b"new");
        assert_eq!(is_in_use(&place("program.exe.1.old")), Ok(true));
        assert_eq!(remove_folder(temp.path()), Ok(false));
        end(child);
        assert_eq!(is_in_use(&place("program.exe.1.old")), Ok(false));
        remove(&place("program.exe.1.old")).unwrap();
    }

    #[test]
    fn whoever_reads_a_file_can_keep_us_from_it() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        let (file, other) = (place("a"), place("b"));
        write_new(&file, b"a").unwrap();
        write_new(&other, b"b").unwrap();
        let reader = open_to_read(&file).unwrap();
        for result in [
            remove(&file),
            rename(&file, &place("c")),
            replace(&other, &file),
        ] {
            assert!(is_held(&result.unwrap_err()));
        }
        drop(reader);
        // An antivirus program is done after a moment.
        let reader = open_to_read(&file).unwrap();
        let waits = thread::spawn(move || {
            thread::sleep(PAUSE);
            drop(reader);
        });
        remove(&file).unwrap();
        waits.join().unwrap();
        assert_eq!(kind(&file), Ok(Kind::Nothing));
    }

    #[test]
    fn links_are_never_followed() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        fs::create_dir(place("target")).unwrap();
        fs::create_dir(place("app-1.4.0")).unwrap();
        fs::write(place(r"target\file"), "precious").unwrap();
        link(&place("app-1.5.0"), &place("target"));
        assert_eq!(kind(&place("app-1.5.0")), Ok(Kind::Other));
        let mut names = folders(temp.path()).unwrap();
        names.sort();
        assert_eq!(names, ["app-1.4.0", "target"]);

        remove(&place("app-1.5.0")).unwrap();
        assert_eq!(kind(&place("app-1.5.0")), Ok(Kind::Nothing));
        assert_eq!(fs::read(place(r"target\file")).unwrap(), b"precious");
        // A real folder in the place of a file is not ours.
        assert!(remove(&place("target")).is_err());
        assert_eq!(remove_folder(&place("target")), Ok(false));
        assert_eq!(remove_folder(&place("app-1.4.0")), Ok(true));
        assert_eq!(remove_folder(&place("app-1.4.0")), Ok(true));
    }

    #[test]
    fn files_are_never_written_over() {
        let temp = tempfile::tempdir().unwrap();
        let place = place(&temp);
        write_new(&place("a"), b"first").unwrap();
        assert!(write_new(&place("a"), b"second").is_err());
        write_new(&place("b"), b"second").unwrap();
        assert!(rename(&place("b"), &place("a")).is_err());
        assert_eq!(read(&place("a"), 5).unwrap(), b"first");
        assert!(read(&place("a"), 4).is_err());
        replace(&place("b"), &place("a")).unwrap();
        assert_eq!(sha256(&place("a")), sha256_of(b"second").map(Some));
        assert_eq!(sha256(&place("b")), Ok(None));
        assert_eq!(sha256(&place(r"missing\b")), Ok(None));
        assert_eq!(remove(&place(r"missing\b")), Ok(()));
    }

    #[test]
    fn a_file_counts_only_with_the_access_list_of_its_folder() {
        let inherited = "O:BAG:SYD:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)";
        assert!(is_inherited_only(inherited));
        assert!(is_inherited_only("O:BAD:AI(A;ID;FA;;;SY)S:(ML;;NW;;;LW)"));
        // Somebody has given the users the right to write it.
        assert!(!is_inherited_only("O:BAD:AI(A;ID;FA;;;SY)(A;;FA;;;BU)"));
        assert!(!is_inherited_only("O:BAD:PAI(A;;FA;;;SY)"));
        assert!(!is_inherited_only("O:BAD:NO_ACCESS_CONTROL"));
        assert!(!is_inherited_only("O:BA"));
    }

    #[test]
    fn an_open_file_can_go() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("lock");
        let file = create_new(&path, None).unwrap();
        // It was not opened for that.
        assert!(delete_open(file).is_err());
        let file = OpenOptions::new()
            .access_mode(windows::Win32::Storage::FileSystem::DELETE.0)
            .share_mode(0)
            .open(&path)?;
        delete_open(file).unwrap();
        assert_eq!(kind(&path), Ok(Kind::Nothing));
        assert_eq!(remove_folder(temp.path()), Ok(true));
        Ok(())
    }
}
