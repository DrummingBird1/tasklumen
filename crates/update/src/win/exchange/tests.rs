use super::*;
use crate::win::disk::interruption::{Kind, after};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use tempfile::TempDir;
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

type Files = BTreeMap<String, Vec<u8>>;

const BEFORE: [(&str, &str); 3] = [
    ("license.txt", "the same in both"),
    ("tasklumen.exe", "old app"),
    ("tl.exe", "old cli"),
];

const AFTER: [(&str, &str); 4] = [
    ("added.dll", "only in the new version"),
    ("license.txt", "the same in both"),
    ("tasklumen.exe", "new app"),
    ("tl.exe", "new cli"),
];

/// What belongs to the user, and nobody may touch it.
const OTHERS: [(&str, &str); 4] = [
    ("notes.old", "a"),
    ("settings.json", "b"),
    ("tasklumen.portable", ""),
    ("tl.exe.bak", "c"),
];

fn files(of: &[(&str, &str)]) -> Files {
    let files = of.iter().chain(&OTHERS);
    files
        .map(|(name, text)| (name.to_string(), text.as_bytes().to_vec()))
        .collect()
}

fn read(folder: &TempDir) -> Files {
    let entries = fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap());
    let files = entries.map(|entry| {
        (
            entry.file_name().into_string().unwrap(),
            fs::read(entry.path()).unwrap(),
        )
    });
    files.collect()
}

fn folder(of: &Files) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in of {
        fs::write(folder.path().join(name), bytes).unwrap();
    }
    folder
}

fn packed<'a>(files: &[(&'a str, &'a str)]) -> Vec<PackedFile<'a>> {
    let files = files.iter();
    files
        .map(|(name, text)| PackedFile {
            name,
            bytes: text.as_bytes(),
        })
        .collect()
}

fn begin(folder: &TempDir) -> Result<Exchange> {
    Exchange::new(folder.path(), &packed(&AFTER))
}

/// Starts the app again and again until one start gets through, and the power goes after one more
/// change each time.
fn start_after_power_cuts(left: &Files, expected: &Files) {
    for changes in 0.. {
        let folder = folder(left);
        let (_, happened) = after(changes, Kind::PowerCut, || tidy(folder.path()));
        tidy(folder.path()).unwrap();
        assert_eq!(
            read(&folder),
            *expected,
            "after {changes} changes of the first start"
        );
        if !happened {
            return;
        }
    }
}

/// What the user finds at the next start after a power cut, and what becomes of it.
fn next_start(left: &Files) {
    let (old, new) = (files(&BEFORE), files(&AFTER));
    let rename = |from: &str| {
        let mut files = left.clone();
        let app = files.remove(from).unwrap();
        files.insert(APP.to_owned(), app);
        files
    };
    match left.get(APP).map(Vec::as_slice) {
        Some(b"old app") => start_after_power_cuts(left, &old),
        Some(b"new app") => start_after_power_cuts(left, &new),
        Some(_) => panic!("half an app"),
        None => {
            // Nothing starts, and the user does what our website says: he gives one of the two
            // complete files its name.
            start_after_power_cuts(&rename("tasklumen.exe.old"), &old);
            start_after_power_cuts(&rename("tasklumen.exe.new"), &new);
            // Or he unpacks a version of his choice over the folder.
            let mut unpacked = left.clone();
            let third = [("tasklumen.exe", "third app"), ("tl.exe", "third cli")];
            let third = third.map(|(name, text)| (name.to_owned(), text.into()));
            unpacked.extend(third.clone());
            let mut expected = new;
            expected.extend(third);
            start_after_power_cuts(&unpacked, &expected);
        }
    }
}

#[test]
fn a_new_version_takes_the_place_of_the_old_one() {
    let folder = folder(&files(&BEFORE));
    let exchange = begin(&folder).unwrap();
    let now = read(&folder);
    for (name, text) in AFTER.iter().chain(&OTHERS) {
        assert_eq!(now[*name], text.as_bytes());
    }
    assert_eq!(now["tasklumen.exe.old"], b"old app");
    assert_eq!(now["tl.exe.old"], b"old cli");
    assert_eq!(now.len(), AFTER.len() + OTHERS.len() + 3);
    assert_eq!(exchange.entries.len(), 3);
    assert_eq!(exchange.entries.last().unwrap().name, APP);

    drop(exchange);
    tidy(folder.path()).unwrap();
    assert_eq!(read(&folder), files(&AFTER));
    // Every other start of the app.
    tidy(folder.path()).unwrap();
    assert_eq!(read(&folder), files(&AFTER));
}

#[test]
fn the_old_version_comes_back() {
    let folder = folder(&files(&BEFORE));
    begin(&folder).unwrap().undo().unwrap();
    assert_eq!(read(&folder), files(&BEFORE));
    // A program that found a virus in the new app has changed or removed it.
    for found in [None, Some("cleaned")] {
        let exchange = begin(&folder).unwrap();
        let app = folder.path().join(APP);
        match found {
            None => fs::remove_file(app).unwrap(),
            Some(text) => fs::write(app, text).unwrap(),
        }
        exchange.undo().unwrap();
        assert_eq!(read(&folder), files(&BEFORE));
    }
}

#[test]
fn a_power_cut_leaves_one_version() {
    let mut without_app = 0;
    for changes in 0.. {
        let folder = folder(&files(&BEFORE));
        let (_, happened) = after(changes, Kind::PowerCut, || begin(&folder));
        let left = read(&folder);
        without_app += usize::from(!left.contains_key(APP));
        next_start(&left);
        if !happened {
            break;
        }
    }
    assert_eq!(without_app, 1, "the app is missing more than once");
}

#[test]
fn a_power_cut_on_the_way_back_leaves_one_version() {
    for changes in 0.. {
        let folder = folder(&files(&BEFORE));
        let exchange = begin(&folder).unwrap();
        let (_, happened) = after(changes, Kind::PowerCut, || exchange.undo());
        next_start(&read(&folder));
        if !happened {
            return;
        }
    }
}

#[test]
fn a_failure_changes_nothing() {
    for changes in 0.. {
        let folder = folder(&files(&BEFORE));
        let (result, happened) = after(changes, Kind::Failure, || begin(&folder));
        if !happened {
            assert!(result.unwrap().is_ok());
            return;
        }
        assert!(result.unwrap().is_err());
        assert_eq!(read(&folder), files(&BEFORE), "{changes}");
    }
}

#[test]
fn a_failure_on_the_way_back_is_repaired_by_the_next_start() {
    for changes in 0.. {
        let folder = folder(&files(&BEFORE));
        let exchange = begin(&folder).unwrap();
        let (result, happened) = after(changes, Kind::Failure, || exchange.undo());
        assert_eq!(result.unwrap().is_err(), happened);
        next_start(&read(&folder));
        if !happened {
            return;
        }
    }
}

/// Setup has closed the old app, so nothing but the open list tells the new one to wait.
#[test]
fn nobody_tidies_up_before_the_decision() {
    let folder = folder(&files(&BEFORE));
    assert_eq!(is_unfinished(folder.path()), Ok(false));
    let exchange = begin(&folder).unwrap();
    let now = read(&folder);
    assert_eq!(is_unfinished(folder.path()), Ok(true));
    tidy(folder.path()).unwrap();
    let error = Exchange::new(folder.path(), &packed(&BEFORE)).unwrap_err();
    assert!(error.is(ERROR_SHARING_VIOLATION), "{error}");
    assert_eq!(read(&folder), now);
    exchange.undo().unwrap();
    assert_eq!(read(&folder), files(&BEFORE));
}

/// A later version is installed although nobody has tidied up after the last exchange.
#[test]
fn the_next_exchange_finishes_the_last_one() {
    for changes in 0.. {
        let folder = folder(&files(&BEFORE));
        let (_, happened) = after(changes, Kind::PowerCut, || begin(&folder));
        let third = [("tasklumen.exe", "third app"), ("tl.exe", "third cli")];
        let exchange = Exchange::new(folder.path(), &packed(&third)).unwrap();
        exchange.undo().unwrap();
        let expected = if happened { &BEFORE[..] } else { &AFTER };
        assert_eq!(read(&folder), files(expected), "{changes}");
        if !happened {
            return;
        }
    }
}

#[test]
fn files_that_are_the_same_stay_where_they_are() {
    let folder = folder(&files(&AFTER));
    let exchange = begin(&folder).unwrap();
    assert!(exchange.entries.is_empty());
    assert_eq!(read(&folder), files(&AFTER));
    exchange.undo().unwrap();
    assert_eq!(read(&folder), files(&AFTER));
}

#[test]
fn what_cannot_be_exchanged_is_refused_before_anything_changes() {
    let refused = |more: &[(&str, &str)], files_to_write: &[(&str, &str)], code| {
        let mut before = files(&BEFORE);
        before.extend(files(more));
        let folder = folder(&before);
        let error = Exchange::new(folder.path(), &packed(files_to_write)).unwrap_err();
        assert_eq!(
            error,
            WinError { code, ..error },
            "{more:?} {files_to_write:?}"
        );
        assert_eq!(read(&folder), before);
    };
    let scoop = [("scoop-install.json", "{}")];
    refused(&scoop, &AFTER, ERROR_NOT_SUPPORTED.0);
    // The user has kept them, and they are not from us.
    for name in [
        "tl.exe.old",
        "tl.exe.new",
        "tasklumen.exe.old",
        "added.dll.new",
    ] {
        refused(&[(name, "mine")], &AFTER, ERROR_ALREADY_EXISTS.0);
    }
    refused(&[], &AFTER[..2], ERROR_INVALID_PARAMETER.0);
    for name in [
        r"..\a.exe",
        "tl.exe.old",
        "a.new",
        "tasklumen.portable",
        "tasklumen.exchange",
        "TASKLUMEN.EXE",
    ] {
        let files = [("tasklumen.exe", "new app"), (name, "x")];
        refused(&[], &files, ERROR_INVALID_PARAMETER.0);
    }
    for list in ["", "{", r#"[{"name":"../a","old":null,"new":"00"}]"#] {
        refused(&[(LIST, list)], &AFTER, ERROR_FILE_CORRUPT.0);
    }
}

#[test]
fn a_file_that_is_read_only_stays_as_it_is() {
    let folder = folder(&files(&BEFORE));
    let protect = |name: &str, is_read_only| {
        let path = folder.path().join(name);
        let mut rights = fs::metadata(&path).unwrap().permissions();
        rights.set_readonly(is_read_only);
        fs::set_permissions(&path, rights).unwrap();
    };
    for name in ["tasklumen.exe", "tl.exe"] {
        protect(name, true);
        assert!(begin(&folder).unwrap_err().is(ERROR_ACCESS_DENIED));
        assert_eq!(read(&folder), files(&BEFORE));
        protect(name, false);
    }
    // This one is the same in both versions.
    protect("license.txt", true);
    drop(begin(&folder).unwrap());
    tidy(folder.path()).unwrap();
    assert_eq!(read(&folder), files(&AFTER));
    protect("license.txt", false);
}

#[test]
fn a_list_leads_to_no_other_folder() {
    let hash = "0".repeat(64);
    for (name, is_read) in [("a.dll", true), ("../a.dll", false), ("a.old", false)] {
        // A later version may say more.
        let list = format!(r#"[{{"name":"{name}","old":null,"new":"{hash}","more":1}}]"#);
        let folder = folder(&files(&[(LIST, &list)]));
        assert_eq!(read_list(folder.path()).is_ok(), is_read, "{name}");
    }
}

/// Not a test of its own: [`Program`] starts it.
#[test]
fn a_program_that_runs_until_its_input_ends() {
    if std::env::var_os("TASKLUMEN_TEST_WAITS").is_some() {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
    }
}

/// A running program from a file with this name.
struct Program(Child);

impl Program {
    fn start(folder: &TempDir, name: &str) -> Self {
        let program = Command::new(folder.path().join(name))
            .args([
                "a_program_that_runs_until_its_input_ends",
                "--test-threads=1",
            ])
            .env("TASKLUMEN_TEST_WAITS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(program)
    }

    fn end(mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success());
    }
}

#[test]
fn the_app_exchanges_its_own_file() {
    let folder = folder(&files(&BEFORE));
    fs::copy(std::env::current_exe().unwrap(), folder.path().join(APP)).unwrap();
    let before = read(&folder);
    let app = Program::start(&folder, APP);
    begin(&folder).unwrap().undo().unwrap();
    assert!(read(&folder) == before);

    drop(begin(&folder).unwrap());
    // The old app has decided and is about to end. The new one waits for that.
    let now = read(&folder);
    assert_eq!(is_unfinished(folder.path()), Ok(true));
    tidy(folder.path()).unwrap();
    assert!(read(&folder) == now);
    app.end();
    assert_eq!(is_unfinished(folder.path()), Ok(false));
    tidy(folder.path()).unwrap();
    assert_eq!(read(&folder), files(&AFTER));
}

/// A program of an editor may run `tl.exe` for days.
#[test]
fn another_program_of_the_old_version_goes_on() {
    let folder = folder(&files(&BEFORE));
    fs::copy(
        std::env::current_exe().unwrap(),
        folder.path().join("tl.exe"),
    )
    .unwrap();
    let cli = Program::start(&folder, "tl.exe");
    drop(begin(&folder).unwrap());
    tidy(folder.path()).unwrap();
    let now = read(&folder);
    assert!(!now.contains_key("tasklumen.exe.old"));
    assert!(now["tl.exe"] == b"new cli" && now.contains_key("tl.exe.old"));
    let error = Exchange::new(folder.path(), &packed(&BEFORE)).unwrap_err();
    assert!(error.is(ERROR_SHARING_VIOLATION), "{error}");
    assert!(read(&folder) == now);
    // Whatever happens to a file meanwhile, the new version stays.
    fs::write(folder.path().join("tl.exe"), "by hand").unwrap();
    tidy(folder.path()).unwrap();
    cli.end();
    tidy(folder.path()).unwrap();
    let mut expected = files(&AFTER);
    expected.extend(files(&[("tl.exe", "by hand")]));
    assert_eq!(read(&folder), expected);
}

/// The new app did not prove itself in time and does not end either.
#[test]
fn the_old_version_comes_back_although_the_new_one_runs() {
    let folder = folder(&files(&BEFORE));
    let own = fs::read(std::env::current_exe().unwrap()).unwrap();
    let new = PackedFile {
        name: APP,
        bytes: &own,
    };
    let exchange = Exchange::new(folder.path(), &[new]).unwrap();
    let app = Program::start(&folder, APP);
    exchange.undo().unwrap();
    let now = read(&folder);
    for (name, text) in BEFORE.iter().chain(&OTHERS) {
        assert_eq!(now[*name], text.as_bytes());
    }
    app.end();
    tidy(folder.path()).unwrap();
    assert_eq!(read(&folder), files(&BEFORE));
}
