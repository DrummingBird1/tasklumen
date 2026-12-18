//! The details that Windows shows for a program file: product, version, company and what the file is
//! (contracts C55), and the icon. A build script writes them as a compiled resource, which the
//! linker takes as it is, so no resource compiler is needed.

/// The company in every program file of ours.
pub const COMPANY: &str = "Solvaris";

/// What one program file says about itself.
pub(crate) struct Details<'a> {
    /// `Tasklumen`, or another name in a build with the keys of a test.
    pub product: &'a str,
    /// The version of the workspace, such as `1.5.0-beta.1`.
    pub version: &'a str,
    /// Which part it is, such as `Tasklumen service`. Windows shows it when it asks for rights.
    pub description: &'a str,
    /// The name of the file without `.exe`.
    pub file: &'a str,
}

/// The icon of every program, as `assets/logo/app.ico`: 19 pictures from 16 to 256 pixels. Made
/// from `app.svg` beside it.
pub(crate) const ICON: &[u8] = include_bytes!("../../../assets/logo/app.ico");

/// The contents of a `.res` file with the icon and one version resource.
pub(crate) fn resource(details: &Details<'_>, icon: &[u8]) -> Vec<u8> {
    // A file of resources begins with an empty one.
    let mut file = header(0, 0, 0, 0);
    let pictures = pictures(icon);
    // The group says which pictures there are, and names each one by its number.
    let mut group = Vec::new();
    for word in [0, 1, u16::try_from(pictures.len()).expect("a few pictures")] {
        group.extend(word.to_le_bytes());
    }
    for (number, (entry, picture)) in (1_u16..).zip(&pictures) {
        file.extend(header(picture.len(), RT_ICON, number, ENGLISH_US));
        file.extend(*picture);
        pad(&mut file);
        group.extend(*entry);
        group.extend(number.to_le_bytes());
    }
    // Windows shows the group with the lowest number.
    file.extend(header(group.len(), RT_GROUP_ICON, 1, ENGLISH_US));
    file.extend(&group);
    pad(&mut file);

    let data = version_info(details);
    file.extend(header(data.len(), RT_VERSION, 1, ENGLISH_US));
    file.extend(&data);
    pad(&mut file);
    file
}

/// The pictures of an `.ico` file: the first 12 bytes of each entry (size, colours, planes, bits and
/// length), and the picture itself.
fn pictures(icon: &[u8]) -> Vec<(&[u8], &[u8])> {
    let word = |at: usize| u16::from_le_bytes([icon[at], icon[at + 1]]);
    let number = |at: usize| u32::from_le_bytes(icon[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!((word(0), word(2)), (0, 1), "not an icon");
    (0..usize::from(word(4)))
        .map(|index| {
            let entry = 6 + 16 * index;
            let (length, start) = (number(entry + 8), number(entry + 12));
            (&icon[entry..entry + 12], &icon[start..start + length])
        })
        .collect()
}

/// Whether a finished program file holds every picture of [`ICON`].
pub(crate) fn has_icon(image: &[u8]) -> bool {
    pictures(ICON)
        .iter()
        .all(|(_, picture)| find(image, picture).is_some())
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const ENGLISH_US: u16 = 0x0409;
const UNICODE: u16 = 1200;
/// `MOVEABLE | PURE`, what a resource compiler writes.
const MEMORY_FLAGS: u16 = 0x0030;

fn header(size: usize, kind: u16, name: u16, language: u16) -> Vec<u8> {
    let mut header = Vec::with_capacity(32);
    header.extend(u32::try_from(size).expect("a small resource").to_le_bytes());
    header.extend(32_u32.to_le_bytes());
    for word in [0xFFFF, kind, 0xFFFF, name] {
        header.extend(word.to_le_bytes());
    }
    header.extend(0_u32.to_le_bytes());
    let flags = if size == 0 { 0 } else { MEMORY_FLAGS };
    header.extend(flags.to_le_bytes());
    header.extend(language.to_le_bytes());
    header.extend([0; 8]);
    header
}

fn version_info(details: &Details<'_>) -> Vec<u8> {
    let (numbers, is_test) = numbers(details.version);
    let [major, minor, patch] = numbers;
    let high = (u32::from(major) << 16) | u32::from(minor);
    let low = u32::from(patch) << 16;
    const VS_FF_PRERELEASE: u32 = 0x2;
    const VOS_NT_WINDOWS32: u32 = 0x0004_0004;
    const VFT_APP: u32 = 1;
    let fixed: Vec<u8> = [
        0xFEEF_04BD,
        0x0001_0000,
        high,
        low,
        high,
        low,
        0x3F,
        if is_test { VS_FF_PRERELEASE } else { 0 },
        VOS_NT_WINDOWS32,
        VFT_APP,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|number: &u32| number.to_le_bytes())
    .collect();

    let original = format!("{}.exe", details.file);
    let strings = [
        ("CompanyName", COMPANY),
        ("FileDescription", details.description),
        ("FileVersion", details.version),
        ("InternalName", details.file),
        ("OriginalFilename", &original),
        ("ProductName", details.product),
        ("ProductVersion", details.version),
    ]
    .map(|(key, value)| {
        let text = wide(value);
        let characters = u16::try_from(text.len() / 2).expect("a short text");
        block(key, Kind::Text, characters, &text, &[])
    });
    let table = block("040904B0", Kind::Text, 0, &[], &strings);
    let string_info = block("StringFileInfo", Kind::Text, 0, &[], &[table]);
    let translation = (u32::from(UNICODE) << 16 | u32::from(ENGLISH_US)).to_le_bytes();
    let var = block("Translation", Kind::Binary, 4, &translation, &[]);
    let var_info = block("VarFileInfo", Kind::Text, 0, &[], &[var]);
    block(
        "VS_VERSION_INFO",
        Kind::Binary,
        52,
        &fixed,
        &[string_info, var_info],
    )
}

/// Major, minor and patch, and whether it is a version before a release, such as `-beta.1`.
fn numbers(version: &str) -> ([u16; 3], bool) {
    let (plain, rest) = version.split_once('-').unwrap_or((version, ""));
    let mut parts = plain.split('.').map(|part| part.parse().expect("a number"));
    let mut next = || parts.next().expect("three numbers");
    ([next(), next(), next()], !rest.is_empty())
}

#[derive(Clone, Copy)]
enum Kind {
    Binary = 0,
    Text = 1,
}

/// One block of a version resource: its length, the length of its value, its kind, its key, its
/// value and its children, each beginning at a multiple of four bytes.
fn block(key: &str, kind: Kind, value_length: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut block = vec![0, 0];
    block.extend(value_length.to_le_bytes());
    block.extend((kind as u16).to_le_bytes());
    block.extend(wide(key));
    pad(&mut block);
    block.extend(value);
    for child in children {
        pad(&mut block);
        block.extend(child);
    }
    let length = u16::try_from(block.len()).expect("a small resource");
    block[..2].copy_from_slice(&length.to_le_bytes());
    block
}

/// UTF-16 with the zero at the end.
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn pad(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}

/// What [`resource`] wrote, as a finished program file has it: the text of each key.
pub(crate) fn strings_in(image: &[u8]) -> Vec<(String, String)> {
    let start = find(image, &wide("StringFileInfo")).expect("no version resource");
    let mut found = Vec::new();
    for key in [
        "CompanyName",
        "FileDescription",
        "FileVersion",
        "OriginalFilename",
        "ProductName",
        "ProductVersion",
    ] {
        let name = wide(key);
        let at = start + find(&image[start..], &name).expect("a key is missing");
        let mut value = at + name.len();
        value += (4 - (value - at + 6) % 4) % 4;
        let text: Vec<u16> = image[value..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        found.push((key.to_owned(), String::from_utf16(&text).unwrap()));
    }
    found
}

fn find(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).position(|window| window == part)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: Details<'static> = Details {
        product: "Tasklumen",
        version: "1.5.0-beta.1",
        description: "Tasklumen service",
        file: "tasklumen-service",
    };

    #[test]
    fn a_version_has_three_numbers_and_says_whether_it_is_released() {
        assert_eq!(numbers("0.1.0"), ([0, 1, 0], false));
        assert_eq!(numbers("1.5.12-beta.1"), ([1, 5, 12], true));
    }

    /// The resources in a file: kind, number and contents.
    fn resources(file: &[u8]) -> Vec<(u16, u16, &[u8])> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < file.len() {
            let size = u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let header = u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
            let word =
                |offset: usize| u16::from_le_bytes([file[at + offset], file[at + offset + 1]]);
            found.push((word(10), word(14), &file[at + header..at + header + size]));
            at += header + size;
            at += (4 - at % 4) % 4;
        }
        found
    }

    #[test]
    fn the_file_begins_with_an_empty_resource_and_ends_on_four_bytes() {
        let file = resource(&DETAILS, ICON);
        assert_eq!(file[..8], [0, 0, 0, 0, 32, 0, 0, 0]);
        assert_eq!(file[8..16], [0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
        assert_eq!(file.len() % 4, 0);
        let found = resources(&file);
        let (kind, _, version) = found.last().unwrap();
        assert_eq!(*kind, RT_VERSION);
        // The whole block has the length that it says.
        assert_eq!(
            u16::from_le_bytes([version[0], version[1]]) as usize,
            version.len()
        );
    }

    #[test]
    fn the_icon_has_every_picture_and_a_group_that_names_them() {
        let file = resource(&DETAILS, ICON);
        let found = resources(&file);
        let pictures = pictures(ICON);
        assert_eq!(pictures.len(), 19);
        let icons: Vec<_> = found
            .iter()
            .filter(|(kind, _, _)| *kind == RT_ICON)
            .collect();
        assert_eq!(icons.len(), pictures.len());
        for ((_, number, bytes), (_, picture)) in icons.iter().zip(&pictures) {
            assert_eq!(bytes, picture, "picture {number}");
        }
        let (_, number, group) = found
            .iter()
            .find(|(kind, _, _)| *kind == RT_GROUP_ICON)
            .unwrap();
        assert_eq!(*number, 1);
        assert_eq!(group.len(), 6 + 14 * pictures.len());
        // The last entry names the last picture.
        assert_eq!(group[group.len() - 2..], [19, 0]);
    }

    #[test]
    fn every_text_can_be_read_back() {
        let strings = strings_in(&resource(&DETAILS, ICON));
        let value = |key: &str| {
            strings
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value("CompanyName"), Some("Solvaris"));
        assert_eq!(value("ProductName"), Some("Tasklumen"));
        assert_eq!(value("FileDescription"), Some("Tasklumen service"));
        assert_eq!(value("ProductVersion"), Some("1.5.0-beta.1"));
        assert_eq!(value("OriginalFilename"), Some("tasklumen-service.exe"));
    }
}
