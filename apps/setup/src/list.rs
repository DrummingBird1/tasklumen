//! The list of the files of a version, which lies beside them as [`file::LIST`].
//!
//! Setup deletes only what such a list names. So whatever else is in our folders stays, and a list
//! that somebody has damaged leads to nothing outside its own folder.
//!
//! The first line is the number of the format and the number of files, so a list that was cut off is
//! seen. Every other line is `hash size name`.

use std::fmt::Write;
use tasklumen_ipc::hex;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::file::sha256_of;
use tasklumen_update::package::{MAX_FILES, PackedFile, is_file_name};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List(Vec<Entry>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// In the folder of the list. Never a path.
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

const FORMAT: &str = "1";

/// The longest text that is read. That is [`MAX_FILES`] of the longest lines, and something more.
pub const MAX_LENGTH: u64 = 16 * 1024;

impl List {
    /// `None`: a name is not allowed or there twice, or a program is missing that every version
    /// has.
    pub fn of(files: &[PackedFile]) -> Result<Option<Self>> {
        let mut entries = Vec::with_capacity(files.len());
        for file in files {
            entries.push(Entry {
                name: file.name.to_owned(),
                size: u64::try_from(file.bytes.len()).unwrap_or(u64::MAX),
                sha256: sha256_of(file.bytes)?,
            });
        }
        let list = Self::checked(entries);
        let has_all = |list: &Self| file::PROGRAMS.iter().all(|name| list.entry(name).is_some());
        Ok(list.filter(has_all))
    }

    fn checked(mut entries: Vec<Entry>) -> Option<Self> {
        entries.sort_by(|one, other| one.name.cmp(&other.name));
        let names = || entries.iter().map(|entry| entry.name.as_str());
        let is_good = entries.len() <= MAX_FILES
            && names().all(|name| is_file_name(name) && name != file::LIST)
            && names().zip(names().skip(1)).all(|(one, next)| one != next);
        is_good.then_some(Self(entries))
    }

    pub fn to_text(&self) -> String {
        let mut text = format!("{FORMAT} {}\n", self.0.len());
        for Entry { name, size, sha256 } in &self.0 {
            // Writing to a text in memory cannot fail.
            let _ = writeln!(text, "{} {size} {name}", hex::encode(sha256));
        }
        text
    }

    /// `None`: this is no list, or a damaged one. The list of another version may name other
    /// programs than this one has.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        // The number of files is compared below, with everything else.
        let (FORMAT, _) = lines.next()?.split_once(' ')? else {
            return None;
        };
        let entry = |line: &str| {
            let mut parts = line.splitn(3, ' ');
            Some(Entry {
                sha256: hex::decode(parts.next()?)?,
                size: parts.next()?.parse().ok()?,
                name: parts.next()?.to_owned(),
            })
        };
        let list = Self::checked(lines.map(entry).collect::<Option<_>>()?)?;
        // So there is one way to write a list, and nothing that this program has not understood.
        (list.to_text() == text).then_some(list)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.0
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.0.iter().find(|entry| entry.name == name)
    }

    /// For the entry in Settings > Apps.
    pub fn total_size(&self) -> u64 {
        let sizes = self.0.iter().map(|entry| entry.size);
        sizes.fold(0, u64::saturating_add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn files() -> Vec<PackedFile<'static>> {
        let file = |name| PackedFile { name, bytes: b"x" };
        file::PROGRAMS
            .map(file)
            .into_iter()
            .chain([file("notes.txt")])
            .collect()
    }

    fn list() -> List {
        List::of(&files()).unwrap().unwrap()
    }

    #[test]
    fn it_says_the_same_after_writing_and_reading() {
        let list = list();
        assert_eq!(List::parse(list.to_text().as_bytes()), Some(list.clone()));
        assert_eq!(list.entries().len(), 8);
        assert_eq!(list.total_size(), 8);
        let entry = list.entry("notes.txt").unwrap();
        assert_eq!((entry.size, entry.sha256), (1, sha256_of(b"x").unwrap()));
        let longest = "a".repeat(64);
        let line = format!("{} {} {longest}\n", hex::encode(&[0; 32]), u64::MAX);
        assert!(u64::try_from(line.len() * (MAX_FILES + 1)).unwrap() < MAX_LENGTH);
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        for name in [
            r"..\x",
            "../x",
            r"c:\x",
            "x:y",
            "",
            ".",
            "con",
            "nul.txt",
            "X.exe",
            "files.lst",
        ] {
            let mut files = files();
            files.push(PackedFile { name, bytes: b"x" });
            assert_eq!(List::of(&files).unwrap(), None, "{name}");
            let text = list().to_text().replace("notes.txt", name);
            assert_eq!(List::parse(text.as_bytes()), None, "{name}");
        }
    }

    #[test]
    fn a_version_has_every_program_once() {
        let mut files = files();
        files.push(files[0]);
        assert_eq!(List::of(&files).unwrap(), None);
        files.truncate(6);
        assert_eq!(List::of(&files).unwrap(), None);
    }

    proptest! {
        /// Whatever happened to the file: either setup reads what it wrote, or it reads nothing.
        #[test]
        fn a_damaged_list_is_not_used(place in 0..600_usize, byte: u8) {
            let good = list().to_text().into_bytes();
            let mut bytes = good.clone();
            let place = place % bytes.len();
            bytes[place] = byte;
            if let Some(read) = List::parse(&bytes) {
                prop_assert_eq!(read.to_text().into_bytes(), bytes);
                prop_assert!(read.entries().iter().all(|entry| is_file_name(&entry.name)));
            }
            prop_assert_eq!(List::parse(&good[..place]), None);
        }

        #[test]
        fn any_text_can_be_read_without_harm(bytes: Vec<u8>) {
            let _ = List::parse(&bytes);
        }
    }
}
