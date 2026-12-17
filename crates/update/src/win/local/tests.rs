use super::*;
use std::fs;
use std::io::Read;
use std::process::Command;
use windows::Win32::Foundation::{ERROR_CANT_RESOLVE_FILENAME, ERROR_SHARING_VIOLATION};
use windows::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;

/// A server that does not exist. If a test asks for it anyway, it takes seconds.
const SHARE: &str = r"\??\UNC\tasklumen.invalid\share";

fn folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("real")).unwrap();
    fs::write(folder.path().join("real").join("a.pkg"), "content").unwrap();
    folder
}

fn content(path: &Path) -> String {
    let mut text = String::new();
    open(path).unwrap().read_to_string(&mut text).unwrap();
    text
}

/// The data of a mount point with this target.
fn mount_point(target: &str) -> Vec<u8> {
    let target: Vec<u8> = target.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let length = target.len() as u16;
    let mut data = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for number in [length + 12, 0, 0, length, length + 2, 0] {
        data.extend(number.to_le_bytes());
    }
    data.extend(target);
    // Both names end with a 0.
    data.extend([0; 4]);
    data
}

/// Makes a link out of an empty folder. A normal user may do that, with any target.
fn lead_to(folder: &Path, target: &str) {
    let data = mount_point(target);
    let folder = {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        // FILE_FLAG_BACKUP_SEMANTICS and FILE_FLAG_OPEN_REPARSE_POINT
        options.write(true).custom_flags(0x0220_0000);
        options.open(folder).unwrap()
    };
    // SAFETY: the folder is open during the call, and the function gets the length of the data.
    unsafe {
        DeviceIoControl(
            raw(&folder),
            FSCTL_SET_REPARSE_POINT,
            Some(data.as_ptr().cast()),
            data.len() as u32,
            None,
            0,
            None,
            None,
        )
    }
    .unwrap();
}

fn new_link(place: &Path, target: &str) {
    fs::create_dir(place).unwrap();
    lead_to(place, target);
}

fn name_of(folder: &Path) -> String {
    format!(r"\??\{}", folder.display())
}

#[test]
fn a_file_on_this_pc_is_opened_and_stays_as_it_is() {
    let folder = folder();
    let path = folder.path().join("real").join("a.pkg");
    assert_eq!(content(&path), "content");
    let upper = path.to_str().unwrap().to_uppercase();
    assert_eq!(content(Path::new(&upper)), "content");
    let detour = folder.path().join(r"real\..\real\.\a.pkg");
    assert_eq!(content(&detour), "content");

    let open = open(&path).unwrap();
    let error = fs::write(&path, "other").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION.0 as i32));
    assert!(fs::remove_file(&path).is_err());
    drop(open);
    let _writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    assert!(super::open(&path).is_err());
}

#[test]
fn a_path_to_another_place_is_never_opened() {
    for path in [
        r"\\tasklumen.invalid\share\a.pkg",
        "//tasklumen.invalid/share/a.pkg",
        r"\\?\UNC\tasklumen.invalid\share\a.pkg",
        r"\\.\UNC\tasklumen.invalid\share\a.pkg",
        r"\??\UNC\tasklumen.invalid\share\a.pkg",
        r"\\?\GLOBALROOT\Device\Mup\tasklumen.invalid\share\a.pkg",
        r"\\.\pipe\tasklumen",
        r"\\.\PhysicalDrive0",
        r"\\.\C:\a.pkg",
        r"\\?\C:\a.pkg",
        "NUL",
        r"C:\",
        r"C:\a.pkg:stream",
        r"C:\a.pkg::$DATA",
        r"C:\a:b\c.pkg",
    ] {
        let error = open(Path::new(path)).unwrap_err();
        // Only the form with two question marks means the current drive.
        let local = path.starts_with(r"\??\");
        assert!(local || error == OpenError::NotLocal, "{path}: {error}");
    }
    assert!(open(Path::new("")).is_err());
    assert!(open(Path::new("a\0b")).is_err());
}

#[test]
fn a_missing_file_a_folder_and_a_link_are_no_package() {
    let folder = folder();
    let place = |name| folder.path().join(name);
    assert!(open(&place("missing")).is_err());
    assert!(open(&place(r"missing\a.pkg")).is_err());
    assert!(open(&place(r"real\a.pkg\b")).is_err());
    assert!(open(&place("real")).is_err());
    new_link(&place("link"), &name_of(&place("real")));
    assert!(open(&place("link")).is_err());
    // Normal users may make such a link only if Windows is in developer mode.
    let file = std::os::windows::fs::symlink_file(place(r"real\a.pkg"), place("file"));
    assert!(file.is_err() || open(&place("file")).is_err());
}

#[test]
fn a_link_to_a_folder_of_this_pc_is_followed() {
    let folder = folder();
    let place = |name| folder.path().join(name);
    let made = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .args([place("one"), place("real")])
        .output()
        .unwrap();
    assert!(made.status.success());
    assert_eq!(content(&place(r"one\a.pkg")), "content");

    fs::create_dir(place("deep")).unwrap();
    new_link(&place(r"deep\two"), &name_of(folder.path()));
    assert_eq!(content(&place(r"deep\two\one\a.pkg")), "content");

    let link = std::os::windows::fs::symlink_dir(r"..\real", place(r"deep\three"));
    if link.is_ok() {
        assert_eq!(content(&place(r"deep\three\a.pkg")), "content");
    }
}

#[test]
fn a_link_to_another_place_is_never_followed() {
    let folder = folder();
    for (name, target) in [
        ("share", SHARE.to_owned()),
        (
            "mup",
            r"\??\GLOBALROOT\Device\Mup\tasklumen.invalid\share".into(),
        ),
        ("device", r"\Device\Mup\tasklumen.invalid\share".into()),
        (
            "volume",
            r"\??\Volume{00000000-0000-0000-0000-000000000000}\".into(),
        ),
        ("nothing", r"\??\".into()),
    ] {
        let link = folder.path().join(name);
        new_link(&link, &target);
        let started = std::time::Instant::now();
        for path in [link.join("a.pkg"), link.join("b").join("a.pkg")] {
            assert_eq!(open(&path).unwrap_err(), OpenError::NotLocal, "{name}");
        }
        assert!(started.elapsed().as_secs() < 2, "{name} was opened");
    }
    // Also if the way there leads through a harmless link first.
    new_link(&folder.path().join("first"), &name_of(folder.path()));
    let path = folder.path().join(r"first\share\a.pkg");
    assert_eq!(open(&path).unwrap_err(), OpenError::NotLocal);
}

#[test]
fn links_in_a_circle_come_to_an_end() {
    let folder = folder();
    let [one, two] = ["one", "two"].map(|name| folder.path().join(name));
    new_link(&one, &name_of(&two));
    new_link(&two, &name_of(&one));
    let error = open(&one.join("a.pkg")).unwrap_err();
    assert_eq!(error, OpenError::NotLocal);

    let mut target = folder.path().join("real");
    for number in 1..=MAX_LINKS + 1 {
        let link = folder.path().join(format!("link{number}"));
        new_link(&link, &name_of(&target));
        let found = open(&link.join("a.pkg"));
        assert_eq!(found.is_ok(), number <= MAX_LINKS, "{number}");
        target = link;
    }
}

/// The moment between the look at a folder and the next step, in which somebody makes a link to
/// his server out of it.
#[test]
fn a_folder_that_becomes_a_link_is_not_followed() {
    let folder = folder();
    let other = folder.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("a.pkg"), "other").unwrap();
    let place = folder.path().join("real");
    let drive = split(&place).unwrap().0;
    let device = device_of(&drive).unwrap() + r"\";
    let mut open = open_folder(None, OsStr::new(&device)).unwrap();
    for name in split(&place).unwrap().1 {
        open = open_folder(Some(&open), &name).unwrap();
    }
    assert_eq!(read_link(&open), Ok(None));
    fs::remove_file(place.join("a.pkg")).unwrap();
    lead_to(&place, &name_of(&other));
    assert_eq!(read_link(&open), Ok(Some((name_of(&other), false))));
    assert_eq!(fs::read(place.join("a.pkg")).unwrap(), b"other");
    let error = open_folder(Some(&open), OsStr::new("a.pkg")).unwrap_err();
    assert!(error.is(ERROR_CANT_RESOLVE_FILENAME), "{error}");
}

#[test]
fn only_a_disk_inside_this_pc_is_built_in() {
    for device in [
        r"\Device\LanmanRedirector\;Z:0000000000012345\server\share",
        r"\Device\Mup\server\share",
        r"\Device\WebDavRedirector\;W:0000000000012345\server\share",
        r"\Device\Mup",
        r"\Device\NamedPipe",
        r"\Device\",
        r"\??\C:",
        "",
    ] {
        assert_eq!(is_built_in(device), Ok(false), "{device}");
    }
    let windows = std::env::var("SystemDrive").unwrap();
    assert_eq!(is_built_in(&device_of(&windows).unwrap()), Ok(true));
    assert!(device_of("tasklumen").is_err());
}

#[test]
fn a_target_is_an_absolute_path_on_a_drive() {
    let folder = Path::new(r"C:\a\b");
    for (target, relative, expected) in [
        (r"\??\D:\x", false, Some(r"D:\x")),
        (r"..\x", true, Some(r"C:\a\b\..\x")),
        (r"\x", true, Some(r"C:\x")),
        (r"D:\x", false, None),
        (r"\??\UNC\server\share", false, None),
        (r"\??\D:x", false, None),
        (r"\??\x", false, None),
        ("", false, None),
        ("D:x", true, None),
    ] {
        let found = resolve(target, relative, folder);
        assert_eq!(found.as_deref(), expected.map(Path::new), "{target}");
    }
    // This one is absolute, and the next look at it finds out what it is.
    let share = resolve(r"\\server\share\x", true, folder).unwrap();
    assert!(split(&share).is_none());
}

#[test]
fn the_target_of_a_link_is_read_from_its_data() {
    let whole = mount_point(r"\??\C:\x");
    let expected = Some((r"\??\C:\x".to_owned(), false));
    assert_eq!(parse_link(&whole), expected);
    // Without the zeros behind both names everything is still there.
    for length in 0..whole.len() - 4 {
        assert_eq!(parse_link(&whole[..length]), None, "{length}");
    }
    for (place, value) in [(0, 0), (8, 0xff), (10, 0xff), (10, 1)] {
        let mut wrong = whole.clone();
        wrong[place] = value;
        assert_eq!(parse_link(&wrong), None, "{place}");
    }

    let mut symlink = IO_REPARSE_TAG_SYMLINK.to_le_bytes().to_vec();
    symlink.extend([0, 0, 0, 0, 2, 0, 4, 0, 0, 0, 2, 0, 1, 0, 0, 0]);
    symlink.extend(*b"p\0x\0y\0");
    assert_eq!(parse_link(&symlink), Some(("xy".to_owned(), true)));
    symlink[16] = 0;
    assert_eq!(parse_link(&symlink), Some(("xy".to_owned(), false)));
}
