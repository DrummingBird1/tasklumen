//! Builds the programs for one kind of PC and packs them.
//!
//! What is made, in a new folder (`package/<arch>` in the folder of cargo's results, `target` or
//! `CARGO_TARGET_DIR`, unless another is named):
//!
//! | File | What it is |
//! |---|---|
//! | `installed\`, `portable\` | the files of each kind of copy; only the second has `tasklumen.portable` |
//! | | both have the licenses: `license-mit.txt`, `license-apache.txt` and, unless quick, `third-party-licenses.html` |
//! | `<arch>-installed.bin`, `<arch>-portable.bin` | the same, packed, for `tasklumen-release draft` |
//! | `tasklumen-setup-<arch>.exe` | setup, with the payload of an installed copy inside |
//! | `tasklumen-portable-<arch>.zip` | the portable copy: no outer folder and no scripts |
//!
//! The names carry no version, so that a link to the newest release stays the same. Whatever is in
//! `TASKLUMEN_EPOCH`, `TASKLUMEN_SEQ` and `TASKLUMEN_TEST_KEYS` goes into every program.
//!
//! The notices of the crates inside the programs are written by cargo-about, which a package that
//! is not quick needs (`cargo install cargo-about --locked`).

use anyhow::{Context, Result, bail, ensure};
use clap::{Arg, ArgAction, ArgMatches, Command as Cli, value_parser};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tasklumen_ipc::names::file;

pub(crate) struct Options {
    /// Without it: the kind of this PC.
    arch: Option<Arch>,
    quick: bool,
    out: Option<PathBuf>,
}

pub(crate) fn command() -> Cli {
    Cli::new("package")
        .about("Builds the programs for one kind of PC and makes setup and the portable ZIP")
        .arg(
            Arg::new("arch")
                .long("arch")
                .value_parser(["x64", "arm64"])
                .help("The kind of PC. Without it: the kind of this one"),
        )
        .arg(
            Arg::new("quick")
                .long("quick")
                .action(ArgAction::SetTrue)
                .help("Optimized, but built much faster and without panic = \"abort\". Never for a release"),
        )
        .arg(
            Arg::new("out")
                .long("out")
                .value_parser(value_parser!(PathBuf))
                .help("A folder that does not exist yet. Without it: package/<arch> in target or CARGO_TARGET_DIR"),
        )
}

impl Options {
    pub(crate) fn from(matches: &ArgMatches) -> Result<Self> {
        let arch = match matches.get_one::<String>("arch").map(String::as_str) {
            Some("x64") => Some(Arch::X64),
            Some("arm64") => Some(Arch::Arm64),
            Some(other) => bail!("unknown kind of PC: {other}"),
            None => None,
        };
        Ok(Self {
            arch,
            quick: matches.get_flag("quick"),
            out: matches.get_one::<PathBuf>("out").cloned(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arch {
    X64,
    Arm64,
}

impl Arch {
    fn this() -> Result<Self> {
        match std::env::consts::ARCH {
            "x86_64" => Ok(Self::X64),
            "aarch64" => Ok(Self::Arm64),
            other => bail!("Tasklumen is not built for {other}"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }

    fn triple(self) -> &'static str {
        match self {
            Self::X64 => "x86_64-pc-windows-msvc",
            Self::Arm64 => "aarch64-pc-windows-msvc",
        }
    }
}

/// Programs that never run with administrator rights.
const NORMAL: [&str; 3] = ["tasklumen", "tl", "tasklumen-shim"];
/// Those that may. They end at a panic instead of going on (`profile.release-privileged`).
const PRIVILEGED: [&str; 4] = [
    "tasklumen-launcher",
    "tasklumen-elevate",
    "tasklumen-service",
    "tasklumen-setup",
];
/// What setup's build script reads.
const PAYLOAD: &str = "TASKLUMEN_PAYLOAD";
/// Our licenses, from the root of the workspace, and their names in a package. Names in a package
/// are lowercase.
const LICENSES: [(&str, &str); 2] = [
    ("LICENSE-MIT", "license-mit.txt"),
    ("LICENSE-APACHE", "license-apache.txt"),
];
/// The licenses of the crates inside the programs.
const NOTICES: &str = "third-party-licenses.html";

pub(crate) fn run(options: &Options) -> Result<()> {
    let arch = options.arch.map_or_else(Arch::this, Ok)?;
    let root = workspace()?;
    let out = match &options.out {
        Some(out) => std::path::absolute(out)?,
        None => results_folder(&root)?.join("package").join(arch.name()),
    };
    ensure!(
        !out.exists(),
        "{} exists already. Nothing is written over an earlier result",
        out.display()
    );
    let (normal, privileged) = match options.quick {
        true => ("quick", "quick"),
        false => ("release", "release-privileged"),
    };
    let results = results_folder(&root)?;
    let built = |profile: &str| results.join(arch.triple()).join(profile);

    build(&root, arch, normal, &NORMAL, None)?;
    build(&root, arch, privileged, &PRIVILEGED, None)?;
    let installed = out.join("installed");
    let portable = out.join("portable");
    fs::create_dir_all(&installed)?;
    fs::create_dir_all(&portable)?;
    for (programs, profile) in [(&NORMAL[..], normal), (&PRIVILEGED[..], privileged)] {
        for program in programs {
            let name = format!("{program}.exe");
            fs::copy(built(profile).join(&name), installed.join(&name))
                .with_context(|| format!("copy {name}"))?;
        }
    }
    for name in [file::APP, file::CLI] {
        fs::copy(installed.join(name), portable.join(name))?;
    }
    for folder in [&installed, &portable] {
        for (from, name) in LICENSES {
            fs::copy(root.join(from), folder.join(name)).with_context(|| format!("copy {from}"))?;
        }
    }
    if !options.quick {
        notices(&root, &installed.join(NOTICES))?;
        fs::copy(installed.join(NOTICES), portable.join(NOTICES))?;
    }
    let installed_payload = out.join(format!("{}-installed.bin", arch.name()));
    write_payload(&installed, &installed_payload)?;
    // The same payload updates per-user copies, so the marker that makes a copy portable is only in
    // the ZIP.
    write_payload(
        &portable,
        &out.join(format!("{}-portable.bin", arch.name())),
    )?;
    fs::write(portable.join(file::PORTABLE), b"")?;

    // The same program once more, now with the payload inside.
    build(
        &root,
        arch,
        privileged,
        &["tasklumen-setup"],
        Some(installed_payload.into_os_string()),
    )?;
    let setup = out.join(format!("tasklumen-setup-{}.exe", arch.name()));
    fs::copy(built(privileged).join(file::SETUP), &setup)?;
    zip(
        &portable,
        &out.join(format!("tasklumen-portable-{}.zip", arch.name())),
    )?;
    // A later build without the variable would make the program without the payload again.
    eprintln!("made {}", out.display());
    Ok(())
}

/// The folder of the workspace, from where `cargo xtask` was started.
fn workspace() -> Result<PathBuf> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent()
        .map(Path::to_path_buf)
        .context("xtask lies in the workspace")
}

/// Where cargo puts what it builds: `CARGO_TARGET_DIR`, relative to the folder of the workspace, or
/// `target` in it.
fn results_folder(root: &Path) -> Result<PathBuf> {
    Ok(match std::env::var_os("CARGO_TARGET_DIR") {
        Some(folder) if !folder.is_empty() => std::path::absolute(root.join(folder))?,
        _ => root.join("target"),
    })
}

fn build(
    root: &Path,
    arch: Arch,
    profile: &str,
    programs: &[&str],
    payload: Option<OsString>,
) -> Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(root);
    if profile == "release-privileged" {
        // Control Flow Guard. Setup's build script refuses the profile without it.
        command.args(["--config", ".cargo/privileged.toml"]);
    }
    command
        .args(["build", "--locked", "--workspace", "--profile", profile])
        .args(["--target", arch.triple()]);
    for program in programs {
        command.args(["--bin", program]);
    }
    match payload {
        Some(path) => command.env(PAYLOAD, path),
        None => command.env_remove(PAYLOAD),
    };
    let status = command.status().context("start cargo")?;
    ensure!(status.success(), "cargo build {programs:?}: {status}");
    Ok(())
}

/// Writes the licenses of the crates inside the programs, with `tools/release/about.toml`.
fn notices(root: &Path, to: &Path) -> Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let release = Path::new("tools").join("release");
    let status = Command::new(cargo)
        .current_dir(root)
        .args(["about", "generate", "--fail", "--locked", "--config"])
        .arg(release.join("about.toml"))
        .arg(release.join("about.hbs"))
        .arg("--output-file")
        .arg(to)
        .status()
        .context("start cargo about")?;
    ensure!(
        status.success(),
        "cargo about: {status}. Without --quick it is needed: cargo install cargo-about --locked"
    );
    Ok(())
}

/// All files of the folder, packed with the code that `tasklumen-release pack` uses.
fn write_payload(folder: &Path, to: &Path) -> Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .ok()
            .context("a name in UTF-8")?;
        files.push((name, fs::read(entry.path())?));
    }
    files.sort();
    let named: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    fs::write(to, tasklumen_release::pack(&named)?)?;
    Ok(())
}

/// With the `tar` of Windows, which every supported version has. The files lie at the top.
fn zip(folder: &Path, to: &Path) -> Result<()> {
    let windows = std::env::var_os("SystemRoot").context("SystemRoot")?;
    let tar = Path::new(&windows).join("System32").join("tar.exe");
    let mut names: Vec<OsString> = fs::read_dir(folder)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<_>>()?;
    names.sort();
    let status = Command::new(&tar)
        .arg("-a")
        .arg("-c")
        .arg("-f")
        .arg(to)
        .arg("-C")
        .arg(folder)
        .args(&names)
        .status()
        .context("start tar")?;
    ensure!(status.success(), "tar: {status}");
    let listed = Command::new(&tar).arg("-t").arg("-f").arg(to).output()?;
    let listed = String::from_utf8(listed.stdout)?;
    let mut inside: Vec<&str> = listed.lines().collect();
    inside.sort_unstable();
    let expected: Vec<String> = names
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    ensure!(inside == expected, "the ZIP holds {inside:?}");
    Ok(())
}
