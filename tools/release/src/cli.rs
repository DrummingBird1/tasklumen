//! The command line. The scripts that build a release and those that test setup use it.

use crate::{Key, Signed, draft, pack, package, sign_json, to_json};
use anyhow::{Context, Result, bail, ensure};
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command, value_parser};
use semver::Version;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tasklumen_ipc::hex;
use tasklumen_update::UpdateError;
use tasklumen_update::order::{Installed, Offer, Order, judge};
use tasklumen_update::package::Package;
use tasklumen_update::release::{Kind, PRODUCT, Target, name_package};
use tasklumen_update::verify::{KEYS, KeyRole, SignedRelease, Verified, key_id, verify};

/// The payloads that a manifest can name, as options of `draft`.
const PAYLOADS: [(&str, Target, Kind); 4] = [
    ("x64-installed", Target::X64, Kind::Installed),
    ("x64-portable", Target::X64, Kind::Portable),
    ("arm64-installed", Target::Arm64, Kind::Installed),
    ("arm64-portable", Target::Arm64, Kind::Portable),
];

/// Every command writes new files only and never over an old one.
pub fn command() -> Command {
    let file = |name: &'static str| {
        Arg::new(name)
            .required(true)
            .value_parser(value_parser!(PathBuf))
    };
    let number = |name: &'static str| Arg::new(name).long(name).required(true);
    let payloads = PAYLOADS.map(|(name, _, _)| {
        Arg::new(name)
            .long(name)
            .value_name("payload")
            .value_parser(value_parser!(PathBuf))
    });
    Command::new("tasklumen-release")
        .about("Makes the files of a release")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("new-key")
                .about("Makes a key. Its secret half goes to a file, its public half is printed")
                .arg(file("secret").help("A new file outside of every repository")),
        )
        .subcommand(
            Command::new("pack")
                .about("Packs programs for setup or for a package. They keep their names")
                .arg(file("payload"))
                .arg(
                    file("file")
                        .num_args(1..)
                        .help("A file, or a folder with files and without other folders"),
                ),
        )
        .subcommand(
            Command::new("draft")
                .about("Writes release.json for a version")
                .arg(file("release.json"))
                .arg(
                    Arg::new("version")
                        .long("version")
                        .required(true)
                        .value_parser(Version::parse),
                )
                .arg(number("epoch").value_parser(value_parser!(u32)))
                .arg(number("seq").value_parser(value_parser!(u64)))
                .args(payloads)
                .arg(
                    Arg::new("revoke")
                        .long("revoke")
                        .value_name("public key")
                        .action(ArgAction::Append)
                        .help("A stolen key. Counts only in a release that the recovery key signs"),
                ),
        )
        .subcommand(
            Command::new("sign")
                .about("Writes release.sig for release.json")
                .arg(file("release.json"))
                .arg(file("release.sig"))
                .arg(
                    file("key")
                        .long("key")
                        .required(false)
                        .action(ArgAction::Append)
                        .help("A file from new-key"),
                )
                .arg(
                    Arg::new("key-env")
                        .long("key-env")
                        .value_name("variable")
                        .action(ArgAction::Append)
                        .help("The same text in a variable of the environment, for test keys only"),
                )
                .group(
                    ArgGroup::new("keys")
                        .args(["key", "key-env"])
                        .required(true)
                        .multiple(true),
                ),
        )
        .subcommand(
            Command::new("package")
                .about("Writes the file that the app downloads and that setup installs")
                .arg(
                    file("package").help(
                        "A new file, or a folder: then it gets the name that the app asks for",
                    ),
                )
                .arg(file("release.json"))
                .arg(file("release.sig"))
                .arg(file("payload")),
        )
        .subcommand(
            Command::new("check")
                .about(
                    "Checks packages as a copy of the app does that knows the keys of this source",
                )
                .arg(
                    file("package")
                        .num_args(1..)
                        .help("A package, or a folder with packages and nothing else"),
                )
                .arg(
                    file("over")
                        .long("over")
                        .required(false)
                        .value_name("package")
                        .help(
                            "One of an older release: would a copy with that one take the others?",
                        ),
                ),
        )
}

pub fn run(arguments: &ArgMatches) -> Result<()> {
    let (name, arguments) = arguments.subcommand().context("no command")?;
    match name {
        "new-key" => new_key(arguments),
        "pack" => pack_files(arguments),
        "draft" => write_draft(arguments),
        "sign" => sign_file(arguments),
        "package" => write_package(arguments),
        "check" => check_packages(arguments, &|signed| verify(signed, &[])),
        _ => bail!("{name} is not a command"),
    }
}

fn new_key(arguments: &ArgMatches) -> Result<()> {
    let secret = path(arguments, "secret")?;
    ensure!(
        !is_in_repository(secret)?,
        "{} is in a repository, where a secret key must never be",
        secret.display()
    );
    let key = Key::new()?;
    write_new(secret, key.to_text().as_bytes())?;
    println!("{}", hex::encode(&key.public()));
    Ok(())
}

/// Whether somebody could commit this file by accident.
fn is_in_repository(file: &Path) -> Result<bool> {
    let file = std::path::absolute(file)?;
    let folder = file.parent().context("this is not the name of a file")?;
    // Without links, which could lead into a repository.
    let folder = folder
        .canonicalize()
        .with_context(|| format!("there is no folder {}", folder.display()))?;
    Ok(folder.ancestors().any(|above| above.join(".git").exists()))
}

fn pack_files(arguments: &ArgMatches) -> Result<()> {
    let files = files(arguments, "file")?;
    let files = files
        .iter()
        .map(|path| {
            let name = path.file_name().and_then(|name| name.to_str());
            let name = name.with_context(|| format!("{} has no name", path.display()))?;
            Ok((name, read(path)?))
        })
        .collect::<Result<Vec<_>>>()?;
    let files: Vec<_> = files
        .iter()
        .map(|(name, bytes)| (*name, &bytes[..]))
        .collect();
    write_new(path(arguments, "payload")?, &pack(&files)?)
}

/// A folder stands for everything in it.
fn files(arguments: &ArgMatches, name: &str) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in arguments.get_many::<PathBuf>(name).into_iter().flatten() {
        if !path.is_dir() {
            files.push(path.clone());
            continue;
        }
        let entries = path
            .read_dir()
            .with_context(|| format!("cannot read {}", path.display()))?;
        for entry in entries {
            files.push(entry?.path());
        }
    }
    Ok(files)
}

fn write_draft(arguments: &ArgMatches) -> Result<()> {
    let mut payloads = Vec::new();
    for (name, target, kind) in PAYLOADS {
        if let Some(path) = arguments.get_one::<PathBuf>(name) {
            payloads.push((target, kind, read(path)?));
        }
    }
    let payloads: Vec<_> = payloads
        .iter()
        .map(|(target, kind, payload)| (*target, *kind, &payload[..]))
        .collect();
    let order = Order {
        epoch: *value(arguments, "epoch")?,
        seq: *value(arguments, "seq")?,
    };
    let version = value::<Version>(arguments, "version")?.clone();
    let mut release = draft(version, order, now()?, &payloads)?;
    for public in arguments.get_many::<String>("revoke").into_iter().flatten() {
        let public = hex::decode(public).context("a public key is 64 hex digits in lower case")?;
        release.revoked_keys.push(key_id(&public));
    }
    write_new(path(arguments, "release.json")?, &to_json(&release)?)
}

fn sign_file(arguments: &ArgMatches) -> Result<()> {
    let json = read(path(arguments, "release.json")?)?;
    let mut keys = Vec::new();
    for path in arguments.get_many::<PathBuf>("key").into_iter().flatten() {
        let text = String::from_utf8(read(path)?).unwrap_or_default();
        keys.push(Key::from_text(&text).with_context(|| path.display().to_string())?);
    }
    for name in arguments
        .get_many::<String>("key-env")
        .into_iter()
        .flatten()
    {
        keys.push(from_environment(name).with_context(|| name.clone())?);
    }
    let sig = sign_json(&json, &keys.iter().collect::<Vec<_>>())?;
    write_new(path(arguments, "release.sig")?, &sig)?;
    for key in &keys {
        println!("{} {}", hex::encode(&key.id()), describe(key));
    }
    Ok(())
}

/// For a workflow that rehearses a release with test keys. A key that real programs trust never
/// comes this way: whoever takes over the workflow must not be able to make an update.
fn from_environment(name: &str) -> Result<Key> {
    let text = std::env::var(name)
        .ok()
        .context("the variable is missing")?;
    let key = Key::from_text(&text)?;
    let real = PRODUCT == "tasklumen" && role(&key).is_some();
    ensure!(!real, "this key is a real one and must not be here");
    Ok(key)
}

fn role(key: &Key) -> Option<KeyRole> {
    let mut keys = KEYS.iter();
    let found = keys.find(|(_, public)| *public == key.public());
    found.map(|(role, _)| *role)
}

fn describe(key: &Key) -> &'static str {
    match role(key) {
        Some(KeyRole::Release) => "is the release key",
        Some(KeyRole::Recovery) => "is the recovery key",
        None => "is not a key in crates/update/src/keys.rs",
    }
}

fn write_package(arguments: &ArgMatches) -> Result<()> {
    let signed = Signed {
        json: read(path(arguments, "release.json")?)?,
        sig: read(path(arguments, "release.sig")?)?,
    };
    let payload = read(path(arguments, "payload")?)?;
    let package = package(&signed, &payload)?;
    // A key that is not in this source tree yet cannot be checked here.
    match verify(&SignedRelease::new(&signed.json, &signed.sig)?, &[]) {
        Ok(_) | Err(UpdateError::NoKeys | UpdateError::UnknownKey) => {}
        Err(error) => return Err(error).context("no app would accept this package"),
    }
    let name = name_package(&signed.json, &payload)?;
    let mut to = path(arguments, "package")?.to_owned();
    if to.is_dir() {
        to.push(&name);
    }
    write_new(&to, &package)?;
    println!("{name}");
    Ok(())
}

type Verify<'a> = &'a dyn Fn(&SignedRelease) -> Result<Verified, UpdateError>;

fn check_packages(arguments: &ArgMatches, verify: Verify) -> Result<()> {
    let older = arguments.get_one::<PathBuf>("over");
    let older = older.map(|path| accept(path, verify)).transpose()?;
    let files = files(arguments, "package")?;
    ensure!(!files.is_empty(), "there is no package");
    for path in files {
        let (release, name) = accept(&path, verify)?;
        ensure!(
            path.file_name() == Some(name.as_ref()),
            "the app would ask for {name} and not for {}",
            path.display()
        );
        if let Some((older, _)) = &older {
            let installed = Installed {
                version: older.release().version.clone(),
                order: older.release().order(),
            };
            let offer = judge(&release, &installed, now()?).context(name.clone())?;
            let version = installed.version;
            ensure!(
                offer != Offer::Nothing,
                "{name} is nothing new for {version}"
            );
        }
        println!("{name}");
    }
    Ok(())
}

/// What the app does with a package that it has downloaded, and setup does again.
fn accept(path: &Path, verify: Verify) -> Result<(Verified, String)> {
    let package = Package::parse(read(path)?)?;
    let release = package.signed().and_then(|signed| verify(&signed));
    let release = release.and_then(|release| Ok((release, package.name()?)));
    release.with_context(|| format!("no app would accept {}", path.display()))
}

fn path<'a>(arguments: &'a ArgMatches, name: &str) -> Result<&'a Path> {
    value::<PathBuf>(arguments, name).map(PathBuf::as_path)
}

fn value<'a, T: Clone + Send + Sync + 'static>(
    arguments: &'a ArgMatches,
    name: &str,
) -> Result<&'a T> {
    let value = arguments.get_one(name);
    value.with_context(|| format!("{name} is missing"))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

/// A script that runs twice must not replace what may be published already.
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let written = File::create_new(path).and_then(|mut file| file.write_all(bytes));
    written.with_context(|| format!("cannot write {}", path.display()))
}

/// In seconds since 1970.
fn now() -> Result<i64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(i64::try_from(now.as_secs())?)
}

#[cfg(test)]
mod tests;
