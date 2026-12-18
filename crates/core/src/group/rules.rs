//! Decides to which group a process belongs. The first rule that fits counts.

use super::{
    Known, Member,
    paths::{below, folder_of, is_inside, same_name},
};
use crate::{
    derive::{Facts, Hosts},
    model::{GroupId, Identity, Mono, ProcClass, ProcId, ProcRow, Sig, Why},
};
use std::{collections::HashMap, sync::Arc};

/// These start other programs for the user or for Windows, and what they start is not a part of
/// them.
const LAUNCHERS: [&str; 24] = [
    "explorer.exe",
    "services.exe",
    "svchost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "userinit.exe",
    "winlogon.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "openconsole.exe",
    "windowsterminal.exe",
    "wsl.exe",
    "bash.exe",
    "mintty.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "conemu.exe",
    "conemu64.exe",
    "conemuc.exe",
    "conemuc64.exe",
    "cmder.exe",
    "hyper.exe",
];

/// Stores keep the games that they install below their own folder, in one with such a name.
const LIBRARIES: [&str; 2] = ["steamapps", "games"];

/// The browser inside of other apps. It lies in a folder of its own, but it works only for the app
/// that started it.
const EMBEDDED_BROWSER: &str = "msedgewebview2.exe";

const SERVICE_HOST: &str = "svchost.exe";

/// What holds a group together besides parents and children.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Bond {
    Package(Arc<str>),
    /// The name that Windows groups windows on the taskbar by.
    AppId(Arc<str>),
    Machines,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Something that decides it is not known yet.
    Wait,
    Join(GroupId),
    /// A group of its own. Others can join it later by the bond.
    Own(Option<Bond>),
}

/// Everything that the rules look at.
pub(super) struct Rules<'a> {
    pub(super) facts: &'a Facts,
    pub(super) known: &'a Known<'a>,
    pub(super) hosts: &'a Hosts<'a>,
    pub(super) members: &'a HashMap<ProcId, Member>,
    pub(super) bonds: &'a HashMap<Bond, GroupId>,
}

impl Rules<'_> {
    /// The group in which the process stays. `first` is the time when it was seen first.
    pub(super) fn settle(&self, row: &ProcRow, first: Mono) -> Decision {
        if row.class != ProcClass::Program {
            return Decision::Own(None);
        }
        let Some(identity) = self.known.identities.get(&row.id) else {
            return Decision::Wait;
        };
        if let Sig::Value(Some(package)) = &identity.package {
            return self.bond(Bond::Package(package.family.clone()));
        }
        if self.is_machine(row, identity) {
            return self.bond(Bond::Machines);
        }
        if self.hosts.services(row.id).len() > 0 {
            return Decision::Own(None);
        }
        let windows = match self.known.windows {
            Sig::Value((_, windows)) => windows,
            Sig::Unavailable(Why::NotSampledYet) => return Decision::Wait,
            Sig::Unavailable(_) => &[],
        };
        if self.can_become_host(row, first) {
            return Decision::Wait;
        }
        let own = identity.app_id.value().and_then(Option::as_ref);
        let windows = windows.iter().filter(|(id, _)| *id == row.id);
        let mut app_ids = own
            .into_iter()
            .chain(windows.filter_map(|(_, top)| top.app_id.as_ref()));
        // A browser has windows with several names, one for each page that was installed as an app.
        if let Some(app_id) = app_ids.next()
            && app_ids.all(|other| other == app_id)
        {
            return self.bond(Bond::AppId(app_id.clone()));
        }
        self.tree(row, identity)
    }

    /// As long as only names and parents are known: the group of a parent with the same name.
    pub(super) fn guess(&self, row: &ProcRow) -> Option<GroupId> {
        let parent = self.known.row(row.parent?)?;
        let fits = row.class == ProcClass::Program
            && parent.session == row.session
            && same_name(&parent.name, &row.name)
            && !is_launcher(parent);
        fits.then(|| self.members.get(&parent.id))?
            .map(|member| member.group)
    }

    fn bond(&self, bond: Bond) -> Decision {
        match self.bonds.get(&bond) {
            Some(group) => Decision::Join(*group),
            None => Decision::Own(Some(bond)),
        }
    }

    fn tree(&self, row: &ProcRow, identity: &Identity) -> Decision {
        let parent = row.parent.and_then(|parent| self.known.row(parent));
        let Some(parent) = parent else {
            return Decision::Own(None);
        };
        if parent.class != ProcClass::Program || is_launcher(parent) {
            return Decision::Own(None);
        }
        let Some(of_parent) = self.known.identities.get(&parent.id) else {
            return Decision::Wait;
        };
        let is_part = same_name(&row.name, EMBEDDED_BROWSER)
            || match (&identity.path, &of_parent.path) {
                (Some(path), Some(parent)) => self.is_same_app(path, parent),
                _ => same_name(&row.name, &parent.name),
            };
        if !is_part {
            return Decision::Own(None);
        }
        match self.members.get(&parent.id) {
            Some(member) if member.is_settled => Decision::Join(member.group),
            _ => Decision::Wait,
        }
    }

    /// Whether the program of a child is the one of its parent, or a part of it.
    fn is_same_app(&self, path: &str, parent: &str) -> bool {
        if same_name(path, parent) {
            return true;
        }
        let folder = folder_of(parent);
        let Some(rest) = below(path, folder) else {
            return false;
        };
        let mut folders = folder_of(rest).split(['\\', '/']);
        let is_library = |name: &str| LIBRARIES.iter().any(|library| same_name(library, name));
        !self.is_shared(folder) && !folders.any(is_library)
    }

    /// Whether programs that have nothing to do with each other lie in this folder.
    fn is_shared(&self, folder: &str) -> bool {
        let is_system = |folder: &str| {
            let rest = below(folder, &self.facts.system_root);
            rest.is_some_and(|rest| same_name(rest, "System32") || same_name(rest, "SysWOW64"))
        };
        let is_same = |shared: &str| same_name(shared.trim_end_matches(['\\', '/']), folder);
        !folder.contains(['\\', '/'])
            || is_same(&self.facts.system_root)
            || is_system(folder)
            || self
                .facts
                .shared_folders
                .iter()
                .any(|shared| is_same(shared))
    }

    /// Virtual machines run in processes whose names differ, and some have no program file.
    fn is_machine(&self, row: &ProcRow, identity: &Identity) -> bool {
        let start = row.name.get(..5);
        let is_named = same_name(&row.name, "vmwp.exe")
            || start.is_some_and(|start| same_name(start, "vmmem"));
        let path = identity.path.as_deref();
        is_named && path.is_none_or(|path| is_inside(path, &self.facts.system_root))
    }

    /// Whether services may run in this process that the last list of services does not show yet.
    fn can_become_host(&self, row: &ProcRow, first: Mono) -> bool {
        let is_service_host = same_name(&row.name, SERVICE_HOST);
        match self.known.services {
            Sig::Value((read, _)) => {
                let parent = row.parent.and_then(|parent| self.known.row(parent));
                let is_started = parent.is_some_and(|it| same_name(&it.name, "services.exe"));
                (is_service_host || is_started) && read < first
            }
            Sig::Unavailable(Why::NotSampledYet) => is_service_host || row.session == 0,
            Sig::Unavailable(_) => is_service_host,
        }
    }
}

fn is_launcher(row: &ProcRow) -> bool {
    LAUNCHERS
        .iter()
        .any(|launcher| same_name(launcher, &row.name))
}
