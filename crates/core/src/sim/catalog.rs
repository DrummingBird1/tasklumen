//! Everything that can run on the simulated PCs. All apps and firms are invented; only the parts of
//! Windows have their real names.

mod apps;
mod services;
mod system;

pub(super) use apps::APPS;
pub(super) use services::{Host, SERVICES, Service};
pub(super) use system::{SYSTEM, Side, SystemPart};

/// The app of which this program is a part.
pub(super) const TASKLUMEN: &str = "Tasklumen";

pub(super) const SYSTEM32: &str = r"C:\Windows\System32";

/// The folder of the only person who uses these PCs.
pub(super) const PROFILE: &str = r"C:\Users\robin";

/// An app that does not run before a scenario says so.
pub(super) const ON_DEMAND: u64 = u64::MAX;

#[derive(Clone, Copy, Debug)]
pub(super) struct App {
    pub(super) name: &'static str,
    pub(super) publisher: &'static str,
    pub(super) home: Home,
    /// It is open from the beginning on a PC with at least this much memory, in GiB.
    pub(super) from_gib: u64,
    /// The program that starts it. Empty: the desktop.
    pub(super) started_by: &'static str,
    /// The first one starts the others.
    pub(super) parts: &'static [Part],
    /// The titles of its windows, all of its first part.
    pub(super) windows: &'static [&'static str],
    pub(super) habit: Habit,
    /// Windows stops it while nobody looks at it.
    pub(super) sleeps: bool,
}

/// Where a program lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Home {
    /// A folder in the folder for programs.
    Programs(&'static str),
    /// A folder in the profile of the user.
    User(&'static str),
    /// Installed as a package: its family name.
    Package(&'static str),
}

/// One program of an app.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part {
    pub(super) file: &'static str,
    pub(super) args: &'static str,
    /// What the file says about itself. Empty: the name of the app.
    pub(super) about: &'static str,
    /// How often it runs at the same time.
    pub(super) times: u16,
    pub(super) mib: u16,
    pub(super) threads: u16,
    pub(super) handles: u16,
    /// What it does of the work of the app, compared with the other parts.
    pub(super) weight: u16,
    pub(super) service: Option<OwnService>,
    pub(super) elevated: bool,
}

/// A service that an app has installed.
#[derive(Clone, Copy, Debug)]
pub(super) struct OwnService {
    pub(super) name: &'static str,
    pub(super) display_name: &'static str,
    pub(super) about: &'static str,
}

/// What somebody does on a usual day.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Habit {
    /// Thousandths of one processor.
    pub(super) load: u16,
    /// The same on top, for a few seconds.
    pub(super) burst: u16,
    /// KiB per second that it reads and writes.
    pub(super) disk: u16,
    /// KiB per second that it receives.
    pub(super) net: u16,
    /// Thousandths of a graphics card.
    pub(super) graphics: u16,
}

const fn habit(load: u16, burst: u16, disk: u16, net: u16, graphics: u16) -> Habit {
    Habit {
        load,
        burst,
        disk,
        net,
        graphics,
    }
}

const fn part(file: &'static str, mib: u16) -> Part {
    Part {
        file,
        args: "",
        about: "",
        times: 1,
        mib,
        threads: 14,
        handles: 340,
        weight: 1,
        service: None,
        elevated: false,
    }
}

impl Part {
    const fn args(mut self, args: &'static str) -> Self {
        self.args = args;
        self
    }

    const fn about(mut self, about: &'static str) -> Self {
        self.about = about;
        self
    }

    const fn times(mut self, times: u16) -> Self {
        self.times = times;
        self
    }

    const fn size(mut self, threads: u16, handles: u16) -> Self {
        self.threads = threads;
        self.handles = handles;
        self
    }

    const fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    const fn service(
        mut self,
        name: &'static str,
        display_name: &'static str,
        about: &'static str,
    ) -> Self {
        self.service = Some(OwnService {
            name,
            display_name,
            about,
        });
        self
    }

    const fn elevated(mut self) -> Self {
        self.elevated = true;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn about_forty_apps_with_names_of_their_own() {
        let names: HashSet<_> = APPS.iter().map(|app| app.name).collect();
        assert_eq!(names.len(), APPS.len());
        assert!((38..=45).contains(&APPS.len()), "{}", APPS.len());
        // A scenario finds a process by the name of its file, so no two apps share one.
        let mut owners = std::collections::HashMap::new();
        for app in APPS {
            for part in app.parts {
                let owner = owners.entry(part.file).or_insert(app.name);
                assert_eq!(*owner, app.name, "{}", part.file);
            }
        }
    }

    #[test]
    fn every_service_has_a_host() {
        for service in SERVICES {
            if let Host::Program(file) = service.host {
                assert!(
                    SYSTEM.iter().any(|part| part.file == file),
                    "{}: {file}",
                    service.name
                );
            }
        }
        let names: HashSet<_> = SERVICES.iter().map(|service| service.name).collect();
        assert_eq!(names.len(), SERVICES.len());
    }
}
