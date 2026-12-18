//! The programs without which Windows does not run, and the services that protect it.

/// Programs in the system folder. Anywhere else, a program with such a name is an ordinary one.
const PROGRAMS: &[&str] = &[
    "csrss.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "lsaiso.exe",
    "lsass.exe",
    "services.exe",
    "smss.exe",
    "wininit.exe",
    "winlogon.exe",
];

/// Services that protect the PC. Windows lets an administrator end some of them, so it needs a
/// list to know them.
pub(crate) const SECURITY_SERVICES: &[&str] = &[
    "BFE",
    "MDCoreSvc",
    "SecurityHealthService",
    "Sense",
    "WdNisSvc",
    "WinDefend",
    "mpssvc",
    "webthreatdefsvc",
    "wscsvc",
];

/// Whether this is a central program of Windows. `system_folder` is [`crate::win::system_folder`].
pub(crate) fn is_core(path: &str, system_folder: &str) -> bool {
    let name = path
        .rsplit_once('\\')
        .filter(|(folder, _)| folder.eq_ignore_ascii_case(system_folder))
        .map(|(_, name)| name);
    name.is_some_and(|name| {
        PROGRAMS
            .iter()
            .any(|program| program.eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_program_in_the_system_folder_counts() {
        let is_core = |path| is_core(path, r"C:\Windows\System32");
        assert!(is_core(r"C:\Windows\System32\lsass.exe"));
        assert!(is_core(r"c:\windows\system32\CSRSS.EXE"));
        assert!(!is_core(r"C:\Windows\lsass.exe"));
        assert!(!is_core(r"C:\Windows\System32\drivers\lsass.exe"));
        assert!(!is_core(r"C:\Users\Public\Windows\System32\lsass.exe"));
        assert!(!is_core(r"C:\Windows\System32\notepad.exe"));
        assert!(!is_core("lsass.exe"));
    }
}
