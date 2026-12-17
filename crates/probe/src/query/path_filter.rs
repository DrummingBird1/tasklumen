//! Which paths may be opened.
//!
//! Opening a path on another PC sends the name of the user there, with a proof of the password. So
//! this has to be decided before anything touches the path.

use crate::win::{
    files::{DriveKind, Link, Look, device_of, drive_kind, full_path, letter_of_volume},
    refused,
};
use tasklumen_core::model::Refused;

/// A file or folder on a drive of this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalPath(String);

impl LocalPath {
    /// Follows every link itself, and looks where it leads before Windows goes there. Another
    /// program can change a folder between this and the opening. It gains nothing: it runs as the
    /// same user, so it could open the other PC itself.
    pub(crate) fn check(path: &str) -> Result<Self, Refused> {
        /// More than one after the other is rare. A circle has no end.
        const LINKS: usize = 8;
        let mut path = full_path(path).map_err(|error| refused(&error))?;
        for _ in 0..=LINKS {
            path = on_a_drive(&path)?;
            match walk(&path)? {
                Walk::Link(target) => path = target,
                Walk::End(look) => {
                    let found = look.path().map_err(|error| refused(&error))?;
                    let found = found.strip_prefix(r"\\?\").and_then(drive_path);
                    return found
                        .map(|path| Self(path.to_owned()))
                        .ok_or(Refused::NotAPath);
                }
            }
        }
        Err(Refused::NotAPath)
    }

    /// Such as `C:\Folder\File.txt`, without any link in it.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// `path` if it looks like `C:\…` and names nothing else than a file.
fn drive_path(path: &str) -> Option<&str> {
    let (drive, rest) = path.split_at_checked(3)?;
    let [letter, b':', b'\\'] = drive.as_bytes() else {
        return None;
    };
    // A second colon names a part of a file, or a device.
    (letter.is_ascii_alphabetic() && !rest.contains(':')).then_some(path)
}

/// The name of the PC in `\\server\share`.
fn server_of(path: &str) -> Option<&str> {
    let server = path.strip_prefix(r"\\")?.split('\\').next()?;
    (!matches!(server, "" | "?" | ".")).then_some(server)
}

fn leaves(server: &str) -> Refused {
    Refused::LeavesThisPc {
        server: server.to_owned(),
    }
}

/// Replaces letters that stand for a folder, and refuses everything that is not on a drive of this
/// PC. It opens nothing.
fn on_a_drive(path: &str) -> Result<String, Refused> {
    /// A letter can stand for a folder on a drive that is one itself.
    const LETTERS: usize = 4;
    let mut path = path.to_owned();
    for _ in 0..LETTERS {
        if let Some(server) = server_of(&path) {
            return Err(leaves(server));
        }
        let checked = drive_path(&path).ok_or(Refused::NotAPath)?;
        let letter = checked.chars().next().ok_or(Refused::NotAPath)?;
        let device = device_of(letter).map_err(|error| refused(&error))?;
        let Some(folder) = device.strip_prefix(r"\??\") else {
            return match drive_kind(letter) {
                DriveKind::Local if !is_redirector(&device) => Ok(path),
                DriveKind::Local | DriveKind::Network => Err(leaves(server_behind(&device))),
                DriveKind::Missing => Err(Refused::NotFound),
            };
        };
        let rest = checked.get(3..).unwrap_or_default();
        path = join(&from_the_kernel(folder)?, rest);
    }
    Err(Refused::NotAPath)
}

/// The parts of Windows that reach other PCs.
fn is_redirector(device: &str) -> bool {
    let name = device.split('\\').nth(2).unwrap_or_default();
    ["Mup", "LanmanRedirector", "WebDavRedirector", "RdpDr"]
        .iter()
        .any(|redirector| redirector.eq_ignore_ascii_case(name))
}

/// The server in `\Device\LanmanRedirector\;Z:0000000000012345\server\share`.
fn server_behind(device: &str) -> &str {
    let parts = device.split('\\').skip(3);
    let mut servers = parts.filter(|part| !part.is_empty() && !part.starts_with(';'));
    servers.next().unwrap_or_default()
}

enum Walk {
    Link(String),
    End(Look),
}

/// Goes down from the drive, one folder at a time, until the first link.
fn walk(path: &str) -> Result<Walk, Refused> {
    let path = match path.trim_end_matches('\\') {
        drive if drive.len() < 3 => path,
        path => path,
    };
    let ends = path
        .char_indices()
        .filter(|(place, letter)| *letter == '\\' && *place > 2)
        .map(|(place, _)| place)
        .chain([path.len()]);
    let mut last = None;
    for end in ends {
        let (folder, rest) = path.split_at_checked(end).ok_or(Refused::NotAPath)?;
        let look = Look::open(folder).map_err(|error| refused(&error))?;
        if let Some(link) = look.link().map_err(|error| refused(&error))? {
            return follow(folder, &link, rest).map(Walk::Link);
        }
        last = Some(look);
    }
    last.map(Walk::End).ok_or(Refused::NotAPath)
}

/// `folder` is a link, and `rest` is what comes after it.
fn follow(folder: &str, link: &Link, rest: &str) -> Result<String, Refused> {
    let target = if !link.relative {
        from_the_kernel(link.target.strip_prefix(r"\??\").unwrap_or(&link.target))?
    } else if let Some(from_root) = link.target.strip_prefix('\\') {
        join(folder.get(..3).unwrap_or_default(), from_root)
    } else {
        let (above, _) = folder.rsplit_once('\\').ok_or(Refused::NotAPath)?;
        join(above, &link.target)
    };
    // This takes out `..`, which the kernel does not do by itself.
    full_path(&join(&target, rest)).map_err(|error| refused(&error))
}

/// A path as the kernel writes it, without `\??\`, as everybody else writes it. Nothing is guessed:
/// for a kind that is not known, there is no path.
fn from_the_kernel(path: &str) -> Result<String, Refused> {
    let starts_with = |start: &str| {
        let (first, rest) = path.split_at_checked(start.len())?;
        first.eq_ignore_ascii_case(start).then_some(rest)
    };
    if let Some(rest) = starts_with(r"UNC\") {
        return Ok(format!(r"\\{rest}"));
    }
    if starts_with("Volume{").is_some() {
        let (volume, rest) = path.split_once('\\').unwrap_or((path, ""));
        let root = letter_of_volume(volume).map_err(|error| refused(&error))?;
        return Ok(join(&root.ok_or(Refused::NotAPath)?, rest));
    }
    // `subst` writes the root of a drive without a separator.
    let path = join(path, "");
    drive_path(&path)
        .map(str::to_owned)
        .ok_or(Refused::NotAPath)
}

fn join(folder: &str, rest: &str) -> String {
    let (folder, rest) = (folder.trim_end_matches('\\'), rest.trim_start_matches('\\'));
    format!(r"{folder}\{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::system_folder;
    use std::{fs, path::PathBuf, process::Command};

    #[test]
    fn a_program_of_windows_is_on_this_pc() {
        let path = format!(r"{}\taskmgr.exe", system_folder());
        let checked = LocalPath::check(&path.to_lowercase()).unwrap();
        assert!(checked.as_str().eq_ignore_ascii_case(&path), "{checked:?}");
        let drive = &path[..3];
        assert_eq!(LocalPath::check(drive).unwrap().as_str(), drive);
        let folder = LocalPath::check(&format!(r"{}\", system_folder())).unwrap();
        assert!(folder.as_str().eq_ignore_ascii_case(system_folder()));
    }

    #[test]
    fn another_pc_is_named_and_never_asked() {
        for path in [
            r"\\server\share\file.txt",
            "//server/share",
            r"\\server",
            r"C:\..\..\\\server\..\..\\",
        ] {
            let refused = LocalPath::check(path);
            if path.starts_with('C') {
                // It stays on the drive.
                assert!(refused.is_ok(), "{refused:?}");
            } else {
                assert_eq!(refused, Err(leaves("server")), "{path}");
            }
        }
    }

    #[test]
    fn a_device_is_no_path() {
        for path in [
            r"\\.\PhysicalDrive0",
            r"\\?\C:\Windows",
            r"\\?\UNC\server\share",
            r"\\.\pipe\name",
            r"\??\C:\Windows",
            r"C:\file.txt:stream",
            "C:\\a\0b",
            "",
        ] {
            assert!(
                matches!(LocalPath::check(path), Err(Refused::NotAPath)),
                "{path}: {:?}",
                LocalPath::check(path)
            );
        }
        let missing = LocalPath::check(r"C:\Tasklumen is not here\file.txt");
        assert_eq!(missing, Err(Refused::NotFound));
    }

    #[test]
    fn a_link_leads_only_to_a_path_that_is_understood() {
        let link = |target: &str, relative| Link {
            target: target.into(),
            relative,
        };
        let to = |target, relative| follow(r"C:\a\link", &link(target, relative), r"\b\c");
        let ok = |path: &str| Ok(path.to_owned());
        assert_eq!(to(r"\??\D:\x", false), ok(r"D:\x\b\c"));
        assert_eq!(to(r"\??\D:\", false), ok(r"D:\b\c"));
        assert_eq!(to("x", true), ok(r"C:\a\x\b\c"));
        assert_eq!(to(r"..\x", true), ok(r"C:\x\b\c"));
        assert_eq!(to(r"\x", true), ok(r"C:\x\b\c"));
        assert_eq!(
            to(r"\??\UNC\server\share", false),
            ok(r"\\server\share\b\c")
        );
        assert_eq!(
            to(r"\??\unc\server\share", false),
            ok(r"\\server\share\b\c")
        );
        for wrong in [
            r"\??\GLOBALROOT\Device\Mup\server",
            r"\Device\Mup\server",
            "x",
            "",
        ] {
            assert_eq!(to(wrong, false), Err(Refused::NotAPath), "{wrong}");
        }
    }

    #[test]
    fn a_network_drive_names_its_server() {
        let device = r"\Device\LanmanRedirector\;Z:0000000000012345\server\share";
        assert!(is_redirector(device) && is_redirector(r"\Device\Mup\;X:1\server\share"));
        assert_eq!(server_behind(device), "server");
        assert!(!is_redirector(r"\Device\HarddiskVolume3"));
    }

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            // It removes a link itself, and not what it points to.
            let _ = fs::remove_dir(self.0.join("link"));
            let _ = fs::remove_dir(self.0.join("far"));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Everybody may make a link of this kind, also without special rights.
    #[test]
    fn links_are_followed_by_us_and_not_by_windows() {
        let name = format!("tasklumen-links-{}", std::process::id());
        let root = Folder(std::env::temp_dir().join(name));
        let real = root.0.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("file.txt"), "x").unwrap();
        let make = |name: &str, target: &str| {
            Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(root.0.join(name))
                .arg(target)
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(make("link", real.to_str().unwrap()));
        let through = root.0.join("link").join("file.txt");
        let direct = LocalPath::check(real.join("file.txt").to_str().unwrap()).unwrap();
        assert_eq!(LocalPath::check(through.to_str().unwrap()), Ok(direct));
        // A circle has an end.
        assert!(make("far", root.0.join("far").to_str().unwrap()));
        let circle = root.0.join("far").join("x");
        assert!(LocalPath::check(circle.to_str().unwrap()).is_err());
    }
}
