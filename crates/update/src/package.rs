//! The file with a new version: `header | release.json | release.sig | payload`.
//!
//! The payload is a table of names, lengths and bytes, and no archive format. So there are no
//! folders in it, no links, and no path that could lead somewhere else.
//!
//! | Header | Bytes |
//! |---|---|
//! | `TLUPACK1` | 8 |
//! | length of `release.json` | 4 |
//! | length of `release.sig` | 4 |
//! | length of the payload | 4 |
//!
//! | Payload | Bytes |
//! |---|---|
//! | `TLUFILE1` | 8 |
//! | number of files | 4 |
//! | for each file: the length of its name | 4 |
//! | its name | |
//! | the length of the file | 4 |
//! | the file | |
//!
//! Numbers are little endian. The files come in the order of their names, the parts follow each
//! other without a gap, and nothing comes after the last one. So the same files have one spelling
//! only.

use crate::UpdateError;
use crate::release::name_package;
use crate::verify::SignedRelease;
use std::fmt;

/// The most bytes of a package.
pub const MAX_PACKAGE: usize = 200 * 1024 * 1024;

/// The most files in a payload.
pub const MAX_FILES: usize = 64;

/// The most characters of [`PackedFile::name`].
const MAX_NAME: usize = 64;

/// The first bytes of a package. An old setup must not take a newer format for this one.
const PACKAGE: [u8; 8] = *b"TLUPACK1";

/// The first bytes of a payload.
const PAYLOAD: [u8; 8] = *b"TLUFILE1";

/// A package in memory, where nobody can change it any more. Only its division into parts has been
/// looked at.
pub struct Package {
    bytes: Vec<u8>,
}

struct Parts<'a> {
    json: &'a [u8],
    sig: &'a [u8],
    payload: &'a [u8],
}

impl Package {
    /// The bytes before the three parts.
    pub const HEADER: usize = 20;

    pub fn parse(bytes: Vec<u8>) -> Result<Self, UpdateError> {
        if bytes.len() > MAX_PACKAGE {
            return Err(UpdateError::TooLarge);
        }
        let package = Self { bytes };
        package.parts()?;
        Ok(package)
    }

    /// For the tool that makes a release.
    pub fn join(json: &[u8], sig: &[u8], payload: &[u8]) -> Result<Self, UpdateError> {
        let mut bytes = PACKAGE.to_vec();
        for part in [json, sig, payload] {
            bytes.extend(length(part)?);
        }
        for part in [json, sig, payload] {
            bytes.extend(part);
        }
        Self::parse(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// For [`crate::verify::verify`].
    pub fn signed(&self) -> Result<SignedRelease<'_>, UpdateError> {
        let parts = self.parts()?;
        SignedRelease::new(parts.json, parts.sig)
    }

    /// For the tool that makes a release: the name of this package on the server. Checks everything
    /// that the app does except the signatures, for whatever PC the package is.
    pub fn name(&self) -> Result<String, UpdateError> {
        let payload = self.payload()?;
        Payload::parse(payload)?;
        name_package(self.signed()?.bytes, payload)
    }

    /// Nobody has compared it with the release yet: see [`crate::verify::Verified::payload`].
    pub(crate) fn payload(&self) -> Result<&[u8], UpdateError> {
        Ok(self.parts()?.payload)
    }

    fn parts(&self) -> Result<Parts<'_>, UpdateError> {
        let mut rest = Reader(&self.bytes);
        rest.expect(PACKAGE)?;
        let (json, sig, payload) = (rest.number()?, rest.number()?, rest.number()?);
        let parts = Parts {
            json: rest.take(json)?,
            sig: rest.take(sig)?,
            payload: rest.take(payload)?,
        };
        rest.end()?;
        Ok(parts)
    }
}

impl fmt::Debug for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a package of {} bytes", self.bytes.len())
    }
}

/// The files of a version. Every name is safe to use as the name of a new file in one folder, and
/// all names are different.
#[derive(Debug)]
pub struct Payload<'a> {
    files: Vec<PackedFile<'a>>,
}

#[derive(Clone, Copy)]
pub struct PackedFile<'a> {
    /// 1 to 64 characters from `a-z 0-9 - _ .`. The first one is a letter and the last one is not
    /// a dot. Never the name of a device, such as `nul.txt`.
    pub name: &'a str,
    pub bytes: &'a [u8],
}

impl<'a> Payload<'a> {
    /// For the tool that makes a release. The order of the files does not matter.
    pub fn new(mut files: Vec<PackedFile<'a>>) -> Result<Self, UpdateError> {
        files.sort_unstable_by_key(|file| file.name);
        Self::checked(files)
    }

    /// For the payload inside the setup program itself. The one in a package comes from
    /// [`crate::verify::Verified::payload`].
    pub fn parse(bytes: &'a [u8]) -> Result<Self, UpdateError> {
        let mut rest = Reader(bytes);
        rest.expect(PAYLOAD)?;
        let count = rest.number()?;
        if count > MAX_FILES {
            return Err(UpdateError::Malformed);
        }
        let mut files = Vec::with_capacity(count);
        for _ in 0..count {
            let name = std::str::from_utf8(rest.part()?).map_err(|_| UpdateError::Malformed)?;
            let bytes = rest.part()?;
            files.push(PackedFile { name, bytes });
        }
        rest.end()?;
        Self::checked(files)
    }

    fn checked(files: Vec<PackedFile<'a>>) -> Result<Self, UpdateError> {
        let names = files.iter().all(|file| is_file_name(file.name));
        // Each name once, and in one order only.
        let order = files.is_sorted_by(|one, next| one.name < next.name);
        if files.len() > MAX_FILES || !names || !order {
            return Err(UpdateError::Malformed);
        }
        Ok(Self { files })
    }

    pub fn files(&self) -> &[PackedFile<'a>] {
        &self.files
    }

    /// What [`Payload::parse`] reads.
    pub fn to_bytes(&self) -> Result<Vec<u8>, UpdateError> {
        let count = u32::try_from(self.files.len()).map_err(|_| UpdateError::TooLarge)?;
        let mut bytes = [PAYLOAD.as_slice(), &count.to_le_bytes()].concat();
        for file in &self.files {
            for part in [file.name.as_bytes(), file.bytes] {
                bytes.extend(length(part)?);
                bytes.extend(part);
            }
        }
        Ok(bytes)
    }
}

impl fmt::Debug for PackedFile<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} bytes", self.name, self.bytes.len())
    }
}

/// Whether a file of a payload may have this name: see [`PackedFile::name`].
pub fn is_file_name(name: &str) -> bool {
    let allowed = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
    };
    name.len() <= MAX_NAME
        && name.starts_with(|first: char| first.is_ascii_lowercase())
        && name.bytes().all(allowed)
        && !name.ends_with('.')
        && !is_device(name)
}

/// In every folder Windows may take these names for a device, whatever follows the first dot.
fn is_device(name: &str) -> bool {
    let name = name.split('.').next().unwrap_or(name);
    let port = ["com", "lpt"]
        .iter()
        .find_map(|kind| name.strip_prefix(kind))
        .is_some_and(|number| matches!(number.as_bytes(), [b'0'..=b'9']));
    port || matches!(name, "con" | "prn" | "aux" | "nul")
}

/// The length of a part, as it stands before the part.
fn length(part: &[u8]) -> Result<[u8; 4], UpdateError> {
    let length = u32::try_from(part.len()).map_err(|_| UpdateError::TooLarge)?;
    Ok(length.to_le_bytes())
}

/// Takes one part after the other from the front, and never more than there is.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], UpdateError> {
        let split = self.0.split_at_checked(length);
        let (part, rest) = split.ok_or(UpdateError::Malformed)?;
        self.0 = rest;
        Ok(part)
    }

    fn number(&mut self) -> Result<usize, UpdateError> {
        let split = self.0.split_first_chunk();
        let (number, rest) = split.ok_or(UpdateError::Malformed)?;
        self.0 = rest;
        usize::try_from(u32::from_le_bytes(*number)).map_err(|_| UpdateError::Malformed)
    }

    fn part(&mut self) -> Result<&'a [u8], UpdateError> {
        let length = self.number()?;
        self.take(length)
    }

    fn expect(&mut self, magic: [u8; 8]) -> Result<(), UpdateError> {
        if self.take(magic.len())? == magic {
            Ok(())
        } else {
            Err(UpdateError::Malformed)
        }
    }

    fn end(self) -> Result<(), UpdateError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(UpdateError::Malformed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{self, PRODUCT};
    use proptest::prelude::*;

    fn file<'a>(name: &'a str, bytes: &'a [u8]) -> PackedFile<'a> {
        PackedFile { name, bytes }
    }

    fn content<'a>(payload: &Payload<'a>) -> Vec<(&'a str, &'a [u8])> {
        let files = payload.files().iter();
        files.map(|file| (file.name, file.bytes)).collect()
    }

    /// A payload as an attacker writes it, without any check.
    fn table(files: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut bytes = PAYLOAD.to_vec();
        bytes.extend((files.len() as u32).to_le_bytes());
        for part in files.iter().flat_map(|(name, bytes)| [*name, *bytes]) {
            bytes.extend(length(part).unwrap());
            bytes.extend(part);
        }
        bytes
    }

    fn refused(bytes: &[u8]) -> bool {
        Payload::parse(bytes).err() == Some(UpdateError::Malformed)
    }

    /// Setups of every age read this.
    #[test]
    fn the_layout_stays() {
        let files = vec![file("tl.exe", b"two"), file("a", b"")];
        let payload = Payload::new(files).unwrap().to_bytes().unwrap();
        let expected = b"TLUFILE1\x02\0\0\0\x01\0\0\0a\0\0\0\0\x06\0\0\0tl.exe\x03\0\0\0two";
        assert_eq!(payload, expected);
        let package = Package::join(b"{}", b"sig", b"files").unwrap();
        let expected = b"TLUPACK1\x02\0\0\0\x03\0\0\0\x05\0\0\0{}sigfiles";
        assert_eq!(package.as_bytes(), expected);
        assert_eq!(package.as_bytes()[Package::HEADER..], *b"{}sigfiles");
    }

    /// These files are also the first input of the fuzz targets. One that is refused at once would
    /// find nothing.
    #[test]
    fn a_package_from_before_is_still_read() {
        let example = |name: &str| {
            let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/corpus");
            std::fs::read(std::path::Path::new(corpus).join(name)).unwrap()
        };
        let package = Package::parse(example("package/package")).unwrap();
        assert_eq!(package.signed().unwrap().sigs.len(), 1);
        assert_eq!(package.payload(), Ok(&example("package/payload")[..]));
        let payload = Payload::parse(package.payload().unwrap()).unwrap();
        let expected = [
            ("license.txt", &b""[..]),
            ("tasklumen.exe", b"one"),
            ("tl.exe", b"two"),
        ];
        assert_eq!(content(&payload), expected);

        // A build that trusts the keys of a test refuses the rest, because it is another product.
        if PRODUCT != "tasklumen" {
            return;
        }
        let name = "tasklumen-1.4.0-x64-installed-1.7.pkg";
        assert_eq!(package.name().as_deref(), Ok(name));
        for name in ["release/stable", "release/recovery"] {
            assert!(release::parse(&example(name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn the_same_files_give_the_same_payload() {
        let [one, two] = [file("a.exe", b"1"), file("b.exe", b"2")];
        let bytes = |files| Payload::new(files).unwrap().to_bytes().unwrap();
        assert_eq!(bytes(vec![one, two]), bytes(vec![two, one]));
        assert!(Payload::new(vec![one, one]).is_err());
        assert!(Payload::new(vec![file("A.exe", b"")]).is_err());
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let long = "a".repeat(65);
        for name in [
            "",
            ".",
            "..",
            ".a",
            "a.",
            "a..",
            "-a",
            "_a",
            "1a",
            "A",
            "aB",
            "a b",
            "a ",
            " a",
            "../a",
            r"..\a",
            "a/b",
            r"a\b",
            "/a",
            r"\a",
            "c:",
            "c:a",
            "a:b",
            "a*",
            "a?",
            "a\"",
            "a<",
            "a|",
            "a\0",
            "a\n",
            "a\u{7f}",
            "\u{e4}",
            "a\u{202e}exe",
            "nul",
            "nul.txt",
            "con",
            "con.a.b",
            "prn",
            "aux.exe",
            "com1",
            "com0.exe",
            "lpt9",
            "lpt1.txt",
            &long,
        ] {
            assert!(!is_file_name(name), "{name:?}");
            assert!(refused(&table(&[(name.as_bytes(), b"")])), "{name:?}");
        }
        assert!(refused(&table(&[(b"\xff", b"")])));
        for name in [
            "a",
            "tasklumen.exe",
            "a..b",
            "a-1_2.3",
            "com",
            "com10",
            "comet1",
            "lpta",
            "null",
            "nul1.txt",
            "console",
            &long[1..],
        ] {
            let bytes = table(&[(name.as_bytes(), b"x")]);
            let payload = Payload::parse(&bytes).unwrap();
            assert_eq!(content(&payload), [(name, &b"x"[..])]);
        }
    }

    #[test]
    fn every_name_is_there_once_and_in_its_place() {
        assert!(Payload::parse(&table(&[(b"a", b""), (b"b", b"")])).is_ok());
        assert!(refused(&table(&[(b"a", b""), (b"a", b"")])));
        assert!(refused(&table(&[(b"b", b""), (b"a", b"")])));
        assert!(refused(&table(&[(b"a", b""), (b"b", b""), (b"a", b"")])));
    }

    #[test]
    fn there_are_at_most_64_files() {
        let names: Vec<_> = (0..65).map(|n| format!("f{n:02}").into_bytes()).collect();
        let files: Vec<_> = names.iter().map(|name| (&name[..], &b""[..])).collect();
        assert!(Payload::parse(&table(&files[..64])).is_ok());
        assert!(refused(&table(&files)));
        // Nobody reserves memory for a number that somebody claims.
        let mut many = table(&[]);
        many[8..].fill(0xff);
        assert!(refused(&many));
    }

    #[test]
    fn nothing_is_missing_and_nothing_is_left() {
        let whole = table(&[(b"a", b"12"), (b"b", b"3")]);
        assert!(Payload::parse(&whole).is_ok());
        for length in 0..whole.len() {
            assert!(refused(&whole[..length]), "{length}");
        }
        assert!(refused(&[&whole[..], b"\0"].concat()));

        let package = Package::join(b"json", b"sig", b"files").unwrap();
        let whole = package.as_bytes();
        for length in 0..whole.len() {
            let error = Package::parse(whole[..length].to_vec()).unwrap_err();
            assert_eq!(error, UpdateError::Malformed, "{length}");
        }
        assert!(Package::parse([whole, b"\0"].concat()).is_err());
    }

    #[test]
    fn a_length_beyond_the_end_is_refused() {
        let package = Package::join(b"json", b"sig", b"files").unwrap();
        for place in [8, 12, 16] {
            let mut bytes = package.as_bytes().to_vec();
            bytes[place..place + 4].fill(0xff);
            assert!(Package::parse(bytes).is_err(), "{place}");
        }
    }

    #[test]
    fn a_package_has_a_limit() {
        let error = Package::parse(vec![0; MAX_PACKAGE + 1]).unwrap_err();
        assert_eq!(error, UpdateError::TooLarge);
    }

    proptest! {
        #[test]
        fn what_is_packed_comes_back(
            files in proptest::collection::btree_map(
                "[a-z][a-z0-9_.-]{0,20}[a-z0-9]",
                proptest::collection::vec(any::<u8>(), 0..50),
                0..10,
            ),
            json in proptest::collection::vec(any::<u8>(), 0..50),
            sig in proptest::collection::vec(any::<u8>(), 0..50),
        ) {
            let allowed = files.keys().all(|name| is_file_name(name));
            let files: Vec<_> = files.iter().map(|(name, bytes)| file(name, bytes)).collect();
            let expected: Vec<_> = files.iter().map(|file| (file.name, file.bytes)).collect();
            let payload = Payload::new(files);
            prop_assert_eq!(payload.is_ok(), allowed);
            if let Ok(payload) = payload {
                let bytes = payload.to_bytes().unwrap();
                let package = Package::join(&json, &sig, &bytes).unwrap();
                let package = Package::parse(package.bytes).unwrap();
                let parts = package.parts().unwrap();
                prop_assert_eq!((parts.json, parts.sig), (&json[..], &sig[..]));
                let again = Payload::parse(package.payload().unwrap()).unwrap();
                prop_assert_eq!(content(&again), expected);
            }
        }

        /// What is accepted has one spelling only, so a hash of it says everything.
        #[test]
        fn what_is_read_is_written_the_same_way(
            files in proptest::collection::vec(("[a-c]{1,2}", "[a-z]{0,3}"), 0..4),
            place in any::<proptest::sample::Index>(),
            byte in any::<u8>(),
        ) {
            let files: Vec<_> =
                files.iter().map(|(name, bytes)| (name.as_bytes(), bytes.as_bytes())).collect();
            let mut bytes = table(&files);
            let place = place.index(bytes.len());
            bytes[place] = byte;
            if let Ok(payload) = Payload::parse(&bytes) {
                prop_assert_eq!(payload.to_bytes().unwrap(), bytes);
            }
        }
    }
}
