//! Whether the tool that stood in before us still exists.

use std::path::{Path, PathBuf};
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::registry::Value;
use windows::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ};

/// Where Windows looks for a program without a folder. Before these it looks in the folder of
/// whoever starts it, and in the current one. Nobody can rely on those two.
const FOLDERS: &str = r"%SystemRoot%\System32;%SystemRoot%;%PATH%";

/// Whether this value names a program that does not exist. Windows would then start nothing at all.
/// A value that names no program is none of those: Windows does not care about it.
///
/// `expand` puts in what stands for a name between two `%`. If it cannot, nobody knows which
/// program is meant, and that is as bad as none.
pub(super) fn is_gone(value: &Value, expand: impl Fn(&str) -> Result<String>) -> bool {
    let Some(line) = text(value) else {
        return false;
    };
    let line = if value.kind == REG_EXPAND_SZ.0 {
        expand(&line)
    } else {
        Ok(line)
    };
    let (Ok(line), Ok(folders)) = (line, expand(FOLDERS)) else {
        return true;
    };
    let folders: Vec<&Path> = folders.split(';').map(Path::new).collect();
    !line.is_empty() && program(&line, &folders).is_none()
}

/// What every program of Windows reads: up to the first 0.
pub(super) fn text(value: &Value) -> Option<String> {
    let is_text = [REG_SZ.0, REG_EXPAND_SZ.0].contains(&value.kind);
    let (pairs, _) = value.data.as_chunks::<2>();
    let units = pairs.iter().map(|pair| u16::from_le_bytes(*pair));
    let units: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
    is_text.then(|| String::from_utf16_lossy(&units))
}

/// The program that `CreateProcessW` starts for a command line. Without quotes it tries every space
/// as the end of the name, the first one first.
pub(super) fn program(line: &str, folders: &[&Path]) -> Option<PathBuf> {
    let names: Vec<&str> = match line.strip_prefix('"') {
        Some(quoted) => quoted.split('"').take(1).collect(),
        None => line
            .match_indices([' ', '\t'])
            .filter_map(|(end, _)| line.get(..end))
            .chain([line])
            .collect(),
    };
    names.into_iter().find_map(|name| {
        let names = [PathBuf::from(name), PathBuf::from(format!("{name}.exe"))];
        names.iter().find_map(|name| find(name, folders))
    })
}

fn find(name: &Path, folders: &[&Path]) -> Option<PathBuf> {
    if name.is_absolute() {
        return name.is_file().then(|| name.to_owned());
    }
    // With a folder that depends on where somebody stands it works only by chance.
    let is_only_a_name = name.components().count() == 1;
    let mut folders = folders
        .iter()
        .filter(|folder| is_only_a_name && folder.is_absolute());
    folders.find_map(|folder| Some(folder.join(name)).filter(|path| path.is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tasklumen_ipc::win::error::WinError;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;

    /// What Windows does with each of these lines was tried with `CreateProcessW`.
    #[test]
    fn it_finds_the_program_that_windows_finds() {
        let folder = tempfile::tempdir().unwrap();
        let tools = folder.path().join("my tools");
        fs::create_dir_all(tools.join("folder.exe")).unwrap();
        for name in ["tool.exe", "noext", "script.cmd"] {
            fs::write(tools.join(name), "").unwrap();
        }
        let path = tools.to_str().unwrap();
        let look = |line: &str| {
            let found = program(line, &[Path::new("relative"), &tools])?;
            Some(found.file_name()?.to_str()?.to_owned())
        };
        for (line, expected) in [
            (format!(r#""{path}\tool.exe""#), "tool.exe"),
            (format!(r#""{path}\tool.exe"-x"#), "tool.exe"),
            (format!(r#""{path}\tool.exe"#), "tool.exe"),
            (format!(r#""{path}\tool" /e"#), "tool.exe"),
            (format!(r"{path}\tool.exe /e"), "tool.exe"),
            (format!("{path}\\tool\t/e"), "tool.exe"),
            (format!(r#""{path}\noext" x"#), "noext"),
            (format!(r"{path}\script.cmd x"), "script.cmd"),
            ("tool.exe /e".to_owned(), "tool.exe"),
            ("tool".to_owned(), "tool.exe"),
        ] {
            assert_eq!(look(&line).as_deref(), Some(expected), "{line}");
        }
        for line in [
            String::new(),
            "\"\"".to_owned(),
            format!(r" {path}\tool.exe"),
            format!(r"{path}\missing.exe"),
            format!(r#""{path}\tool.exe /e""#),
            format!(r"{path}\folder.exe"),
            path.to_owned(),
            r"..\tool.exe".to_owned(),
            "missing.exe".to_owned(),
        ] {
            assert_eq!(look(&line), None, "{line}");
        }
    }

    #[test]
    fn only_a_text_can_name_a_program_that_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("tool.exe"), "").unwrap();
        let path = folder.path().to_str().unwrap();
        let expand = |text: &str| Ok(text.replace("%TOOLS%", path));
        let gone = |kind: u32, text: &str| {
            let mut value = Value::from_text(text);
            value.kind = kind;
            is_gone(&value, expand)
        };
        assert!(!gone(REG_SZ.0, &format!(r"{path}\tool.exe /e")));
        assert!(gone(REG_SZ.0, &format!(r"{path}\other.exe /e")));
        assert!(!gone(REG_EXPAND_SZ.0, r"%TOOLS%\tool.exe /e"));
        assert!(gone(REG_EXPAND_SZ.0, r"%TOOLS%\other.exe /e"));
        // Nobody replaces the variable in a text of this kind.
        assert!(gone(REG_SZ.0, r"%TOOLS%\tool.exe /e"));
        assert!(!gone(REG_SZ.0, ""));
        assert!(!is_gone(&Value::from_number(1), expand));

        // Without a 0 at the end, with a half letter, and with more after the 0.
        let mut odd = Value::from_text(&format!(r"{path}\tool.exe"));
        odd.data.truncate(odd.data.len() - 2);
        odd.data.push(b'x');
        assert!(!is_gone(&odd, expand));
        let mut longer = Value::from_text(&format!(r"{path}\other.exe"));
        longer.data.extend(Value::from_text("more").data);
        assert!(is_gone(&longer, expand));

        let error = |_: &str| Err(WinError::new("expand a text", ERROR_NOT_FOUND));
        let tool = Value::from_text(&format!(r"{path}\tool.exe"));
        assert!(is_gone(&tool, error));
    }
}
