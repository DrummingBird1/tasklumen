//! Files: which one it is, whatever its name, and what is in it.

use super::error::{Context, Result, WinError};
use super::handle::raw;
use super::sd::LocalSd;
use super::wide::Wide;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsHandle, FromRawHandle};
use std::path::Path;
use windows::Win32::Foundation::ERROR_INVALID_NAME;
use windows::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};
use windows::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ID_INFO,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TYPE_DISK, FileAttributeTagInfo, FileIdInfo, GetFileInformationByHandleEx, GetFileType,
};

/// Two paths lead to the same file or folder exactly if these are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    volume: u64,
    file: [u8; 16],
}

impl FileId {
    /// Of a file or a folder, whoever has it open. A link is not followed: it has an identity of
    /// its own, so it is never equal to what it leads to.
    pub fn of_path(path: &Path) -> Result<Self> {
        Self::of(&open_to_look(path)?)
    }

    pub fn of(file: &impl AsHandle) -> Result<Self> {
        let mut found = FILE_ID_INFO::default();
        // SAFETY: the file is open during the call. The structure belongs to this class, outlives
        // the call and consists of numbers.
        unsafe {
            GetFileInformationByHandleEx(
                raw(file),
                FileIdInfo,
                (&raw mut found).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        }
        .context("read the identity of a file")?;
        Ok(Self {
            volume: found.VolumeSerialNumber,
            file: found.FileId.Identifier,
        })
    }
}

/// Opens a file or a folder to ask about it. That keeps nobody from anything. A link is not
/// followed.
pub fn open_to_look(path: &Path) -> Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
        .context("look at a file")
}

/// Opens a file to read it. While it is open, nobody can change it, delete it or give its name to
/// another one. A link, a folder or a device in its place is an error.
pub fn open_to_read(path: &Path) -> Result<File> {
    let what = "open a file";
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .context(what)?;
    if is_plain(&file)? {
        Ok(file)
    } else {
        Err(WinError::new(what, ERROR_INVALID_NAME))
    }
}

/// Whether this is a file on a disk, and neither a folder nor a link.
pub fn is_plain(file: &File) -> Result<bool> {
    // SAFETY: the file is open during the call.
    if unsafe { GetFileType(raw(file)) } != FILE_TYPE_DISK {
        return Ok(false);
    }
    let mut found = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the file is open during the call. The structure belongs to this class, outlives the
    // call and consists of numbers.
    unsafe {
        GetFileInformationByHandleEx(
            raw(file),
            FileAttributeTagInfo,
            (&raw mut found).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    }
    .context("read the kind of a file")?;
    let other = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
    Ok(found.FileAttributes & other.0 == 0)
}

/// Creates a file that did not exist, to write and to read it. Until it is closed, nobody else can
/// open it. It has the access list from its first moment.
pub fn create_new(path: &Path, access: Option<&LocalSd>) -> Result<File> {
    let what = "create a file";
    let path = Wide::new(path)?;
    // SAFETY: the path ends with a 0, and the access list outlives the call.
    let file = unsafe {
        CreateFileW(
            path.pcwstr(),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            access.map(|access| std::ptr::from_ref(access.attributes())),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .context(what)?;
    // SAFETY: the call succeeded, so this is a new handle to a file that only we have.
    Ok(unsafe { File::from_raw_handle(file.0) })
}

/// The SHA-256 of a whole file, wherever it was read to before.
pub fn sha256(mut file: &File) -> Result<[u8; 32]> {
    let what = "read a file";
    file.seek(SeekFrom::Start(0)).context(what)?;
    let mut hasher = Hasher::new()?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let length = match file.read(&mut buffer) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            result => result.context(what)?,
        };
        match buffer.get(..length) {
            Some(read) if !read.is_empty() => hasher.add(read)?,
            _ => return hasher.finish(),
        }
    }
}

/// The SHA-256 of something in memory.
pub fn sha256_of(bytes: &[u8]) -> Result<[u8; 32]> {
    let mut hasher = Hasher::new()?;
    hasher.add(bytes)?;
    hasher.finish()
}

/// The SHA-256 of Windows. The small programs need no other one then.
struct Hasher(BCRYPT_HASH_HANDLE);

impl Hasher {
    fn new() -> Result<Self> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        // SAFETY: the algorithm is a constant of Windows, `hash` outlives the call, and without a
        // buffer Windows takes care of the memory.
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &raw mut hash, None, None, 0) }
            .ok()
            .context("start a hash")?;
        Ok(Self(hash))
    }

    fn add(&mut self, bytes: &[u8]) -> Result<()> {
        // SAFETY: the hash is open, and the call only reads the bytes.
        unsafe { BCryptHashData(self.0, bytes, 0) }
            .ok()
            .context("add to a hash")
    }

    fn finish(self) -> Result<[u8; 32]> {
        let mut result = [0; 32];
        // SAFETY: the hash is open, and the buffer has the length of a SHA-256.
        unsafe { BCryptFinishHash(self.0, &mut result, 0) }
            .ok()
            .context("finish a hash")?;
        Ok(result)
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        // SAFETY: the hash is ours alone and is closed only here.
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;
    use std::fs;
    use std::io::Write;
    use windows::Win32::Foundation::{ERROR_FILE_EXISTS, ERROR_SHARING_VIOLATION};

    #[test]
    fn a_file_is_the_same_under_every_name() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name| folder.path().join(name);
        fs::write(place("one"), "same").unwrap();
        fs::write(place("two"), "same").unwrap();
        fs::hard_link(place("one"), place("three")).unwrap();
        let id = FileId::of_path(&place("one"));
        assert!(id.is_ok());
        assert_ne!(id, FileId::of_path(&place("two")));
        assert_eq!(id, FileId::of_path(&place("three")));
        assert_eq!(id, FileId::of_path(&place("ONE")));
        assert_eq!(id, FileId::of_path(&place(r".\one")));
        // Also while somebody else has it for himself.
        let mut alone = OpenOptions::new();
        let _open = alone.write(true).share_mode(0).open(place("one")).unwrap();
        assert_eq!(id, FileId::of_path(&place("one")));
    }

    #[test]
    fn a_file_stays_as_it_is_while_we_read_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        fs::write(&path, "a").unwrap();
        let file = open_to_read(&path).unwrap();
        for result in [
            fs::write(&path, "b"),
            fs::remove_file(&path),
            fs::rename(&path, folder.path().join("b")),
        ] {
            let error = result.context("a").unwrap_err();
            assert!(error.is(ERROR_SHARING_VIOLATION), "{error}");
        }
        assert!(open_to_read(&path).is_ok());
        drop(file);
        fs::write(&path, "b").unwrap();
    }

    #[test]
    fn only_a_plain_file_is_opened() {
        let folder = tempfile::tempdir().unwrap();
        assert!(open_to_read(folder.path()).is_err());
        assert!(open_to_read(&folder.path().join("missing")).is_err());
        assert!(open_to_read(Path::new(r"\\.\NUL")).is_err());

        // The kind of link that a normal user may create. It leads to a folder.
        let target = folder.path().join("target");
        let link = folder.path().join("link");
        fs::create_dir(&target).unwrap();
        let made = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .args([&link, &target])
            .output()
            .unwrap();
        assert!(made.status.success());
        assert!(fs::metadata(&link).unwrap().is_dir());
        assert_ne!(FileId::of_path(&link), FileId::of_path(&target));
        assert_eq!(is_plain(&open_to_look(&link).unwrap()), Ok(false));
    }

    #[test]
    fn a_new_file_replaces_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let mut file = create_new(&path, None).unwrap();
        file.write_all(b"abc").unwrap();
        assert!(create_new(&path, None).unwrap_err().is(ERROR_FILE_EXISTS));
        assert!(fs::read(&path).is_err());
        assert_eq!(
            hex::encode(&sha256(&file).unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        drop(file);
        assert_eq!(fs::read(&path).unwrap(), b"abc");
    }

    #[test]
    fn a_hash_covers_the_whole_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        fs::write(&path, "").unwrap();
        assert_eq!(
            hex::encode(&sha256(&open_to_read(&path).unwrap()).unwrap()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        fs::write(&path, vec![b'a'; 1_000_000]).unwrap();
        let file = open_to_read(&path).unwrap();
        for _ in 0..2 {
            assert_eq!(
                hex::encode(&sha256(&file).unwrap()),
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
            );
        }
        assert_eq!(sha256_of(&vec![b'a'; 1_000_000]), sha256(&file));
    }
}
