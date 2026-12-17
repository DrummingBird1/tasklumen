//! For which versions of Windows a program was made.
//!
//! The program says so in a text inside of its file. The file is read here like any other one. If
//! Windows mapped it into memory, a disk that is pulled out would end Tasklumen.

use super::path_filter::LocalPath;
use crate::nt::Block;
use std::{fs::File, io, os::windows::fs::FileExt};
use tasklumen_core::model::{OsContext, Why};

/// The newest version that the program knows. Programs that say nothing were made before that
/// began. Those that are part of Windows itself do not say it either, and for them nobody knows.
pub(super) fn os_context(path: &LocalPath) -> Result<OsContext, Why> {
    let file = File::open(path.as_str()).map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => Why::AccessDenied,
        _ => Why::SourceFailed,
    })?;
    let read = |place: u64, length: usize| {
        let mut room = vec![0; length];
        let mut used = 0;
        while let Some(rest) = room.get_mut(used..).filter(|rest| !rest.is_empty()) {
            let count = file.seek_read(rest, place.checked_add(used as u64)?).ok()?;
            if count == 0 {
                break;
            }
            used = used.checked_add(count)?;
        }
        room.truncate(used);
        Some(room)
    };
    known_by(&Image::of(&read).ok_or(Why::NotSupported)?)
}

fn known_by<R: Read>(image: &Image<'_, R>) -> Result<OsContext, Why> {
    match image.manifest().and_then(|text| newest(&text)) {
        Some(version) => Ok(version),
        None if image.made_for_windows_10 => Err(Why::NotSupported),
        None => Ok(OsContext::Vista),
    }
}

/// `place` and `length` to bytes. There can be fewer at the end of the file.
trait Read: Fn(u64, usize) -> Option<Vec<u8>> {}
impl<F: Fn(u64, usize) -> Option<Vec<u8>>> Read for F {}

/// A program file. Every number in it is checked before it is used.
struct Image<'a, R> {
    read: &'a R,
    sections: Vec<Section>,
    /// Where the table of resources begins, once the program runs.
    resources: u32,
    /// Its header wants at least this version, as in all programs of Windows itself.
    made_for_windows_10: bool,
}

#[derive(Clone, Copy)]
struct Section {
    /// Where it lies in memory, and how much of it comes from the file.
    start: u32,
    length: u32,
    /// Where it lies in the file.
    place: u32,
}

impl<'a, R: Read> Image<'a, R> {
    fn of(read: &'a R) -> Option<Self> {
        const SECTION: usize = 40;
        const HEADER: usize = 24 + 256 + 96 * SECTION;
        let first = read(0, 64)?;
        let first = Block::new(&first);
        (first.u16(0)? == 0x5A4D).then_some(())?;
        let start = u64::from(first.u32(0x3C)?);
        // The header with its tables, and no more than 96 sections.
        let header = read(start, HEADER)?;
        let header = Block::new(&header);
        (header.u32(0)? == 0x4550).then_some(())?;
        let count = usize::from(header.u16(6)?);
        let optional = usize::from(header.u16(20)?);
        let tables = match header.u16(24)? {
            0x10B => 24 + 96,
            0x20B => 24 + 112,
            _ => return None,
        };
        // The third table is the one for resources. Not every file has it.
        let tables_end = 24_usize.checked_add(optional)?;
        (tables <= tables_end.checked_sub(3 * 8)?).then_some(())?;
        let resource_table = tables.checked_add(2 * 8)?;
        let resources = header.u32(resource_table)?;
        let made_for_windows_10 = header.u16(24 + 40)? >= 10;
        let sections = header
            .entries(tables_end, count.min(96), SECTION)?
            .filter_map(|section| {
                Some(Section {
                    start: section.u32(12)?,
                    length: section.u32(16)?,
                    place: section.u32(20)?,
                })
            });
        Some(Self {
            read,
            sections: sections.collect(),
            resources,
            made_for_windows_10,
        })
    }

    /// Reads what lies at this address once the program runs.
    fn at(&self, address: u32, length: usize) -> Option<Vec<u8>> {
        let inside = |section: &&Section| {
            address
                .checked_sub(section.start)
                .is_some_and(|offset| offset < section.length)
        };
        let section = self.sections.iter().find(inside)?;
        let offset = address.checked_sub(section.start)?;
        let place = u64::from(section.place).checked_add(offset.into())?;
        (self.read)(place, length)
    }

    fn manifest(&self) -> Option<String> {
        const MANIFEST: u32 = 24;
        const LONGEST: u32 = 256 << 10;
        /// What points to another table, and not to the data.
        const TABLE: u32 = 1 << 31;
        let first = self.entry(0, Some(MANIFEST))?;
        let second = self.entry(first.checked_sub(TABLE)?, None)?;
        let third = self.entry(second.checked_sub(TABLE)?, None)?;
        // This one points to the data, and the table of languages is the last one.
        let data = self.at(self.resources.checked_add(third)?, 16)?;
        let data = Block::new(&data);
        let (address, length) = (data.u32(0)?, data.u32(4)?);
        (length <= LONGEST).then_some(())?;
        let text = self.at(address, length as usize)?;
        // Some are written with 2 bytes for each letter.
        let letters = text.into_iter().filter(|byte| *byte != 0);
        String::from_utf8_lossy(&letters.collect::<Vec<_>>())
            .into_owned()
            .into()
    }

    /// Where the entry with this number points to, or the first one.
    fn entry(&self, table: u32, number: Option<u32>) -> Option<u32> {
        let place = self.resources.checked_add(table)?;
        let head = self.at(place, 16)?;
        let head = Block::new(&head);
        let count = usize::from(head.u16(12)?).checked_add(head.u16(14)?.into())?;
        let count = count.min(4096);
        let entries = self.at(place.checked_add(16)?, count.checked_mul(8)?)?;
        let entries = Block::new(&entries);
        let mut entries = entries.entries(0, count, 8)?;
        let entry = entries.find(|entry| number.is_none() || entry.u32(0) == number)?;
        entry.u32(4)
    }
}

/// `None`: it says nothing.
fn newest(manifest: &str) -> Option<OsContext> {
    const KNOWN: [(&str, OsContext); 4] = [
        ("8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a", OsContext::Ten),
        ("1f676c76-80e1-4239-95bb-83d0f6d0da78", OsContext::EightOne),
        ("4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38", OsContext::Eight),
        ("35138b9a-5d96-4fbd-8e2d-a2440225f93a", OsContext::Seven),
    ];
    let mut text = manifest.to_ascii_lowercase();
    // The usual example has all versions in comments, to be switched on one by one.
    while let Some((before, rest)) = text.split_once("<!--") {
        let after = rest.split_once("-->").map_or("", |(_, after)| after);
        text = format!("{before}{after}");
    }
    let found = KNOWN.iter().find(|(number, _)| text.contains(number));
    found.map(|(_, version)| *version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::system_folder;

    #[test]
    fn programs_of_windows_know_it() {
        let of = |name: &str| {
            let path = format!(r"{}\{name}", system_folder());
            os_context(&LocalPath::check(&path).unwrap())
        };
        assert_eq!(
            of(r"WindowsPowerShell\v1.0\powershell.exe"),
            Ok(OsContext::Ten)
        );
        assert_eq!(of("taskmgr.exe"), Err(Why::NotSupported));
        // It is no program at all.
        assert_eq!(of(r"drivers\etc\hosts"), Err(Why::NotSupported));
    }

    #[test]
    fn a_comment_says_nothing() {
        let seven = r#"<supportedOS Id="{35138B9A-5D96-4FBD-8E2D-A2440225F93A}"/>"#;
        let ten = r#"<supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>"#;
        assert_eq!(newest(&format!("{seven}{ten}")), Some(OsContext::Ten));
        assert_eq!(
            newest(&format!("{seven}<!--{ten}-->")),
            Some(OsContext::Seven)
        );
        assert_eq!(newest(&format!("<!-- a --><!--{ten}")), None);
    }

    /// Nothing in a file can be trusted.
    #[test]
    fn a_broken_file_is_read_without_harm() {
        let path = format!(r"{}\taskmgr.exe", system_folder());
        let whole = std::fs::read(path).unwrap();
        let try_it = |bytes: &[u8]| {
            let read = |place: u64, length: usize| {
                let rest = bytes
                    .get(usize::try_from(place).ok()?..)
                    .unwrap_or_default();
                Some(rest[..rest.len().min(length)].to_vec())
            };
            Image::of(&read).and_then(|image| image.manifest())
        };
        assert!(try_it(&whole).is_some());
        for length in [0, 1, 63, 64, 300, 1000, 5000] {
            try_it(&whole[..length]);
        }
        let mut broken = whole[..8192].to_vec();
        for place in 0..1024 {
            for value in [0, 0x7F, 0xFF] {
                let right = std::mem::replace(&mut broken[place], value);
                try_it(&broken);
                broken[place] = right;
            }
        }
    }
}
