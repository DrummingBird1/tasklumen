//! Which programs and services protect this PC. The engine and the service ask the same way.

use crate::{
    core_windows::SECURITY_SERVICES,
    win::{objects::security_programs, windows_folder},
};
use std::sync::Arc;
use tasklumen_core::model::{SecurityList, Why};
use windows::Win32::System::SecurityCenter::{
    WSC_SECURITY_PROVIDER_ANTISPYWARE, WSC_SECURITY_PROVIDER_ANTIVIRUS,
    WSC_SECURITY_PROVIDER_FIREWALL,
};

/// Only the services in [`SECURITY_SERVICES`]: for when the Security Center does not answer.
pub(crate) fn services_only() -> SecurityList {
    SecurityList {
        services: SECURITY_SERVICES
            .iter()
            .map(|name| Arc::from(*name))
            .collect(),
        folders: Vec::new(),
    }
}

/// With the services in [`SECURITY_SERVICES`].
pub(crate) fn read() -> Result<SecurityList, Why> {
    let mut folders: Vec<Arc<str>> = Vec::new();
    for kind in [
        WSC_SECURITY_PROVIDER_ANTIVIRUS,
        WSC_SECURITY_PROVIDER_FIREWALL,
        WSC_SECURITY_PROVIDER_ANTISPYWARE,
    ] {
        let programs = match security_programs(kind) {
            // Newer versions of Windows count these as protection against viruses.
            Err(_) if kind == WSC_SECURITY_PROVIDER_ANTISPYWARE => continue,
            programs => programs?,
        };
        let variable = |name: &str| std::env::var(name).ok();
        let found = programs
            .iter()
            .filter_map(|path| folder_of(path, windows_folder(), variable));
        folders.extend(found.map(Arc::from));
    }
    folders.sort_unstable();
    folders.dedup();
    Ok(SecurityList {
        folders,
        ..services_only()
    })
}

/// Folders that belong to many programs.
const SHARED: [&str; 11] = [
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "CommonProgramW6432",
    "ProgramData",
    "PUBLIC",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

/// The folder of the program that this names. `None` for a link, and for a folder that would cover
/// far more than one product.
fn folder_of(
    program: &str,
    windows: &str,
    variable: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let program = program.trim().trim_start_matches('"');
    let path = match program
        .strip_prefix('%')
        .and_then(|rest| rest.split_once('%'))
    {
        Some((name, rest)) => format!("{}{rest}", variable(name)?),
        None => program.to_owned(),
    };
    let is_path =
        matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    // Options of the program can have a path in them too.
    let end = path.to_ascii_lowercase().find(".exe").unwrap_or(path.len());
    let (folder, _) = path.get(..end)?.rsplit_once('\\')?;
    let same = |other: &str| folder.eq_ignore_ascii_case(other.trim_end_matches('\\'));
    let in_windows = folder
        .get(..windows.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(windows))
        && matches!(folder.as_bytes().get(windows.len()), None | Some(b'\\'));
    let too_wide = folder.len() <= 2
        || in_windows
        || SHARED
            .iter()
            .filter_map(|name| variable(name))
            .any(|shared| same(&shared));
    (is_path && !too_wide && !folder.contains(r"\..")).then(|| folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::Apartment;

    #[test]
    fn the_list_of_this_pc_has_the_services_of_windows() {
        let _com = Apartment::enter().unwrap();
        match read() {
            Ok(list) => {
                assert!(list.covers_service("WinDefend"));
                assert!(!list.covers_program(&format!(r"{}\notepad.exe", windows_folder())));
                println!("{list:?}");
            }
            // Windows Server has no Security Center.
            Err(why) => assert_eq!(why, Why::NotSupported),
        }
    }

    #[test]
    fn a_folder_covers_one_product_and_not_more() {
        let variable = |name: &str| match name {
            "ProgramFiles" => Some(r"C:\Program Files".to_owned()),
            "ProgramData" => Some(r"C:\ProgramData".to_owned()),
            _ => None,
        };
        let folder = |program| folder_of(program, r"C:\Windows", variable);
        let guard = Some(r"C:\Program Files\Contoso Guard".to_owned());
        assert_eq!(folder(r"C:\Program Files\Contoso Guard\ui.exe"), guard);
        assert_eq!(folder(r"%ProgramFiles%\Contoso Guard\ui.exe"), guard);
        assert_eq!(
            folder(r#""C:\Program Files\Contoso Guard\UI.EXE" /open C:\x\y"#),
            guard
        );
        assert_eq!(
            folder(r"C:\WindowsGuard\ui.exe"),
            Some(r"C:\WindowsGuard".into())
        );
        for nothing in [
            "windowsdefender://",
            "",
            "ui.exe",
            r"C:\ui.exe",
            r"C:\program files\ui.exe",
            r"C:\ProgramData\ui.exe",
            r"c:\windows\ui.exe",
            r"C:\Windows\System32\ui.exe",
            r"C:\Windows\..\ui.exe",
            r"C:\Guard\..\ui.exe",
            r"\\server\share\guard\ui.exe",
            r"%Unknown%\guard\ui.exe",
        ] {
            assert_eq!(folder(nothing), None, "{nothing}");
        }
    }
}
