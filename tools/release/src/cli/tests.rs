use super::*;
use tasklumen_update::package::Payload;
use tasklumen_update::testing::verify_for_test;

#[test]
fn the_command_line_is_consistent() {
    command().debug_assert();
}

/// Scripts in other folders contain these lines.
#[test]
fn the_commands_of_the_scripts_work() {
    for line in [
        "new-key test.key",
        "pack installed.bin a/tasklumen.exe a/tl.exe",
        "draft release.json --version 1.4.0 --epoch 1 --seq 7 --x64-installed installed.bin",
        "sign release.json release.sig --key one.key --key two.key",
        "sign release.json release.sig --key-env TEST_KEY",
        "package tasklumen.pkg release.json release.sig installed.bin",
        "check packages --over old.pkg",
    ] {
        let words = ["tasklumen-release"].into_iter().chain(line.split(' '));
        let result = command().try_get_matches_from(words);
        assert!(result.is_ok(), "{line}: {}", result.unwrap_err());
    }
    let without_key = ["tasklumen-release", "sign", "release.json", "release.sig"];
    assert!(command().try_get_matches_from(without_key).is_err());
}

/// So are those in the description of a release.
#[test]
fn the_commands_of_the_readme_work() {
    let text = include_str!("../../README.md");
    let mut names = Vec::new();
    for line in text
        .lines()
        .filter(|line| line.starts_with("tasklumen-release "))
    {
        let result = command().try_get_matches_from(line.split_whitespace());
        let matches = result.unwrap_or_else(|error| panic!("{line}: {error}"));
        names.extend(matches.subcommand_name().map(str::to_owned));
    }
    for subcommand in command().get_subcommands() {
        let name = subcommand.get_name();
        assert!(names.iter().any(|found| found == name), "{name} is missing");
    }
}

/// A command whose files are below `folder`.
fn arguments(folder: &Path, line: &str) -> Result<ArgMatches> {
    let words = line.split(' ').map(|word| match word.strip_prefix('@') {
        Some(file) => folder.join(file).into_os_string(),
        None => word.into(),
    });
    let words = ["tasklumen-release".into()].into_iter().chain(words);
    Ok(command().try_get_matches_from(words)?)
}

fn execute(folder: &Path, line: &str) -> Result<()> {
    run(&arguments(folder, line)?)
}

fn folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let programs = folder.path().join("programs");
    fs::create_dir(&programs).unwrap();
    fs::write(programs.join("tl.exe"), b"two").unwrap();
    fs::write(programs.join("tasklumen.exe"), b"one").unwrap();
    folder
}

#[test]
fn the_commands_make_a_release() {
    let folder = folder();
    let execute = |line: &str| execute(folder.path(), line).unwrap();
    let read = |name: &str| read(&folder.path().join(name)).unwrap();
    execute("new-key @recovery.key");
    execute("new-key @old.key");
    let key = |name: &str| Key::from_text(&String::from_utf8(read(name)).unwrap()).unwrap();
    let (recovery, old) = (key("recovery.key"), key("old.key"));

    execute("pack @installed.bin @programs");
    execute("pack @same.bin @programs/tl.exe @programs/tasklumen.exe");
    assert_eq!(read("installed.bin"), read("same.bin"));
    execute("pack @portable.bin @programs/tasklumen.exe");
    execute(&format!(
        "draft @recovery.json --version 1.4.0 --epoch 2 --seq 1 --x64-installed @installed.bin \
         --arm64-portable @portable.bin --revoke {}",
        hex::encode(&old.public())
    ));
    execute("sign @recovery.json @recovery.sig --key @recovery.key");
    execute("package @x64.pkg @recovery.json @recovery.sig @installed.bin");
    execute("package @programs @recovery.json @recovery.sig @portable.bin");

    let name = format!("{PRODUCT}-1.4.0-arm64-portable-2.1.pkg");
    for (file, payload) in [
        ("x64.pkg", "installed.bin"),
        (&format!("programs/{name}"), "portable.bin"),
    ] {
        let package = Package::parse(read(file)).unwrap();
        let keys = [(KeyRole::Recovery, recovery.public())];
        let verified = verify_for_test(&package.signed().unwrap(), &keys, &[]).unwrap();
        assert_eq!(verified.revoked_keys(), [old.id()]);
        assert!(package.as_bytes().ends_with(&read(payload)));
    }
    let payload = read("installed.bin");
    assert_eq!(Payload::parse(&payload).unwrap().files().len(), 2);
    let expires = read("recovery.json");
    assert!(String::from_utf8(expires).unwrap().ends_with("}\n"));
}

#[test]
fn nothing_is_overwritten() {
    let folder = folder();
    let execute = |line: &str| execute(folder.path(), line);
    execute("new-key @one.key").unwrap();
    let before = fs::read(folder.path().join("one.key")).unwrap();
    assert!(execute("new-key @one.key").is_err());
    assert_eq!(fs::read(folder.path().join("one.key")).unwrap(), before);
    execute("pack @payload.bin @programs").unwrap();
    assert!(execute("pack @payload.bin @programs").is_err());
}

#[test]
fn a_secret_never_gets_into_a_repository() {
    let folder = folder();
    let inside = folder.path().join("repository").join("deep");
    fs::create_dir_all(&inside).unwrap();
    // In a second working tree of git this is a file.
    fs::write(folder.path().join("repository").join(".git"), b"").unwrap();
    for line in [
        "new-key @repository/one.key",
        "new-key @repository/deep/one.key",
        "new-key @programs/../repository/one.key",
    ] {
        let error = execute(folder.path(), line).unwrap_err();
        assert!(error.to_string().contains("repository"), "{error}");
    }
    assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
    execute(folder.path(), "new-key @programs/one.key").unwrap();
}

#[test]
fn a_folder_with_more_than_files_is_not_packed() {
    let folder = folder();
    fs::create_dir(folder.path().join("programs").join("more")).unwrap();
    assert!(execute(folder.path(), "pack @payload.bin @programs").is_err());
    assert!(!folder.path().join("payload.bin").exists());
}

#[test]
fn a_key_can_come_from_the_environment() {
    // Set by cargo, and not a key.
    let error = from_environment("CARGO_PKG_NAME").err().unwrap();
    assert!(!format!("{error:?}").contains("tasklumen"), "{error:?}");
    let error = from_environment("TASKLUMEN_NO_SUCH_VARIABLE")
        .err()
        .unwrap();
    assert!(error.to_string().contains("missing"));
}

/// The last look at a release before it is published.
#[test]
fn a_package_is_checked_as_an_older_copy_does() {
    let folder = folder();
    let folder = folder.path();
    let execute = |line: &str| execute(folder, line).unwrap();
    execute("new-key @one.key");
    execute("pack @payload.bin @programs");
    // Each one in a folder of its own.
    for (name, version, epoch, seq) in [
        ("old", "1.4.0", 1, 7),
        ("new", "1.5.0", 1, 8),
        ("late", "1.5.0", 1, 6),
        ("bad", "1.3.0", 1, 8),
        ("epoch", "1.5.0", 2, 1),
    ] {
        fs::create_dir(folder.join(name)).unwrap();
        execute(&format!(
            "draft @{name}.json --version {version} --epoch {epoch} --seq {seq} \
             --arm64-installed @payload.bin"
        ));
        execute(&format!("sign @{name}.json @{name}.sig --key @one.key"));
        execute(&format!(
            "package @{name} @{name}.json @{name}.sig @payload.bin"
        ));
    }
    let text = fs::read_to_string(folder.join("one.key")).unwrap();
    let public = Key::from_text(&text).unwrap().public();
    let check = |role, line: &str| {
        let arguments = arguments(folder, line).unwrap();
        let (_, arguments) = arguments.subcommand().unwrap();
        let keys = [(role, public)];
        check_packages(arguments, &|signed| verify_for_test(signed, &keys, &[]))
            .map_err(|error| format!("{error:#}"))
    };
    let old = format!("old/{PRODUCT}-1.4.0-arm64-installed-1.7.pkg");
    let by_release_key = |line: &str| check(KeyRole::Release, line);

    assert_eq!(by_release_key("check @old @new"), Ok(()));
    assert_eq!(by_release_key(&format!("check @new --over @{old}")), Ok(()));
    for (name, reason) in [
        ("old", "nothing new"),
        ("late", "nothing new"),
        ("bad", "nothing new"),
        ("epoch", "not signed with the recovery key"),
    ] {
        let error = by_release_key(&format!("check @{name} --over @{old}")).unwrap_err();
        assert!(error.contains(reason), "{name}: {error}");
    }
    let by_recovery_key = check(KeyRole::Recovery, &format!("check @epoch --over @{old}"));
    assert_eq!(by_recovery_key, Ok(()));

    // Under another name the app would not find it.
    fs::rename(folder.join(&old), folder.join("old/a.pkg")).unwrap();
    assert!(
        by_release_key("check @old")
            .unwrap_err()
            .contains("ask for")
    );
    let mut package = fs::read(folder.join("old/a.pkg")).unwrap();
    *package.last_mut().unwrap() ^= 1;
    fs::write(folder.join(&old), package).unwrap();
    let damaged = by_release_key(&format!("check @{old}")).unwrap_err();
    assert!(damaged.contains("not those of the release"), "{damaged}");
    // The keys of this source did not sign it.
    assert!(super::run(&arguments(folder, "check @new").unwrap()).is_err());
    fs::create_dir(folder.join("empty")).unwrap();
    assert!(by_release_key("check @empty").is_err());
}
