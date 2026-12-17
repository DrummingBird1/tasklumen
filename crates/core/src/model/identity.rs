//! Who a process is, and why it must not be ended.

use super::Sig;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What is read once for each process.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// Only for matching on this PC. It can hold the name of the user, so it never leaves it.
    pub path: Option<Arc<str>>,
    /// `Value(None)`: it is not a packaged app.
    pub package: Sig<Option<Package>>,
    /// The name that Windows groups windows on the taskbar by.
    pub app_id: Sig<Option<Arc<str>>>,
    /// It runs as the user of this program.
    pub same_user: Sig<bool>,
    pub elevated: Sig<bool>,
    /// Windows stops when it ends.
    pub critical: Sig<bool>,
    /// A central part of Windows, recognised by its full path.
    pub core: bool,
    /// From the program file. Anybody can write anything there, so it is never proof of who made
    /// the program.
    pub company: Option<Arc<str>>,
    pub description: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    /// The name of the package without its version. It stays the same over updates.
    pub family: Arc<str>,
    pub display_name: Option<Arc<str>>,
}

/// The security programs of this PC. Tasklumen never offers to end one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityList {
    /// Names of services.
    pub services: Vec<Arc<str>>,
    /// Folders with their programs, without a separator at the end.
    pub folders: Vec<Arc<str>>,
}

impl SecurityList {
    pub fn covers_service(&self, name: &str) -> bool {
        self.services.iter().any(|service| same_name(service, name))
    }

    /// Whether the program lies in one of the folders, at any depth.
    pub fn covers_program(&self, path: &str) -> bool {
        self.folders.iter().any(|folder| {
            let folder = folder.trim_end_matches(['\\', '/']);
            path.char_indices()
                .filter(|(_, letter)| matches!(letter, '\\' | '/'))
                .any(|(end, _)| !folder.is_empty() && same_name(&path[..end], folder))
        })
    }
}

/// Windows ignores case in names.
fn same_name(one: &str, other: &str) -> bool {
    one.chars()
        .flat_map(char::to_lowercase)
        .eq(other.chars().flat_map(char::to_lowercase))
}

/// Why a process is not ended, suspended or slowed down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    /// Windows stops when it ends.
    Critical,
    /// Windows protects it, even from administrators.
    Protected,
    CoreWindows,
    SecuritySoftware,
    /// It is Tasklumen itself.
    SelfTarget,
    /// Services run in it. They have to be stopped as services.
    HostsServices,
    /// More processes than one click should end.
    TooMany,
    Gone,
    /// The number of the process belongs to another one by now.
    IdentityChanged,
    /// The user has no right to do this.
    NotAllowedByAcl,
    /// One of the checks above gave no answer, so nothing is done.
    CheckFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_security_folder_covers_only_what_is_inside() {
        let list = SecurityList {
            services: vec!["WinDefend".into()],
            folders: vec![r"C:\Program Files\Contoso Guard\".into(), "".into()],
        };
        assert!(list.covers_program(r"c:\program files\CONTOSO guard\bin\scan.exe"));
        assert!(list.covers_program(r"C:\Program Files\Contoso Guard\scan.exe"));
        assert!(!list.covers_program(r"C:\Program Files\Contoso Guard 2\scan.exe"));
        assert!(!list.covers_program(r"C:\Program Files\Contoso Guard"));
        assert!(list.covers_service("windefend"));
        assert!(!list.covers_service("WinDefend2"));
    }
}
