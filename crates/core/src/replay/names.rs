//! Invented names and new numbers. The same thing gets the same one in the whole recording.

use crate::model::AppKey;
use std::{collections::HashMap, hash::Hash, sync::Arc};

/// Programs that run on every PC with Windows, so their names say nothing about a person. With them
/// a reader can tell the work of Windows from that of the apps, and so can the rules.
const PROGRAMS: &[&str] = &[
    "System",
    "Secure System",
    "Registry",
    "Memory Compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "sihost.exe",
    "taskhostw.exe",
    "explorer.exe",
    "ctfmon.exe",
    "conhost.exe",
    "dllhost.exe",
    "RuntimeBroker.exe",
    "ApplicationFrameHost.exe",
    "StartMenuExperienceHost.exe",
    "ShellExperienceHost.exe",
    "SearchHost.exe",
    "SearchIndexer.exe",
    "SearchProtocolHost.exe",
    "SearchFilterHost.exe",
    "TextInputHost.exe",
    "audiodg.exe",
    "spoolsv.exe",
    "WmiPrvSE.exe",
    "CompatTelRunner.exe",
    "MsMpEng.exe",
    "MpDefenderCoreService.exe",
    "NisSrv.exe",
    "SecurityHealthService.exe",
    "MoUsoCoreWorker.exe",
    "TrustedInstaller.exe",
    "TiWorker.exe",
    "tasklumen.exe",
    "tl.exe",
];

/// The same for services, and for the groups of them that share a process on a PC with little
/// memory.
const SERVICES: &[&str] = &[
    "wuauserv",
    "UsoSvc",
    "TrustedInstaller",
    "WinDefend",
    "DcomLaunch",
    "WdNisSvc",
    "MDCoreSvc",
    "WaaSMedicSvc",
    "BITS",
    "DoSvc",
    "AppXSvc",
    "InstallService",
    "SysMain",
    "WSearch",
    "DiagTrack",
    "DPS",
    "Winmgmt",
    "Schedule",
    "EventLog",
    "RpcSs",
    "Dnscache",
    "AudioSrv",
    "StorSvc",
    "defragsvc",
    "netsvcs",
    "LocalService",
    "LocalServiceNetworkRestricted",
    "LocalServiceNoNetwork",
    "LocalServiceNoNetworkFirewall",
    "LocalSystemNetworkRestricted",
    "NetworkService",
];

fn listed(list: &[&'static str], name: &str) -> Option<&'static str> {
    list.iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(name))
}

/// Counts things: the first one is 1, and the same one has the same number each time.
#[derive(Debug)]
pub(super) struct Numbers<T>(HashMap<T, u32>);

impl<T> Default for Numbers<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T: Eq + Hash> Numbers<T> {
    pub(super) fn of(&mut self, thing: T) -> u32 {
        let next = self.0.len() as u32 + 1;
        *self.0.entry(thing).or_insert(next)
    }

    pub(super) fn has(&self, thing: &T) -> bool {
        self.0.contains_key(thing)
    }

    /// The same thing turned up in another form.
    fn also(&mut self, before: &T, now: T) {
        if let Some(number) = self.0.get(before).copied() {
            self.0.entry(now).or_insert(number);
        }
    }
}

/// What an app is called in the recording.
#[derive(Clone, Debug)]
pub(super) struct Alias {
    pub(super) key: AppKey,
    pub(super) name: Arc<str>,
    /// All programs in it are called like this. `None`: it is a part of Windows under its own name,
    /// and what else is in there is something of its own.
    program: Option<Arc<str>>,
}

#[derive(Debug, Default)]
pub(super) struct Names {
    apps: Numbers<AppKey>,
    people: Numbers<Arc<str>>,
    computers: Numbers<Arc<str>>,
    zones: Numbers<Arc<str>>,
}

impl Names {
    pub(super) fn app(&mut self, key: &AppKey) -> Alias {
        let (kind, name) = key.as_str().split_once(':').unwrap_or_default();
        let file = name.rsplit('/').next().unwrap_or(name);
        let known = match kind {
            "svc" => listed(SERVICES, name).map(|name| (name, AppKey::of_service(name, false))),
            "exe" => listed(PROGRAMS, file).map(|file| (file, AppKey::of_program(None, file))),
            _ => None,
        };
        if let Some((name, key)) = known {
            return Alias {
                key,
                name: name.into(),
                program: None,
            };
        }
        let name = invented("App", self.apps.of(key.clone()));
        let program = format!("{name}.exe");
        Alias {
            key: match kind {
                "svc" => AppKey::of_service(&name, false),
                "pfn" => AppKey::of_package(&name),
                _ => AppKey::of_program(None, &program),
            },
            name,
            program: Some(program.into()),
        }
    }

    /// At first an app is known only by the name of its file. With its real key it stays the same.
    pub(super) fn app_is_also(&mut self, before: &AppKey, now: &AppKey) {
        self.apps.also(before, now.clone());
    }

    /// The file of a program that belongs to this app.
    pub(super) fn program(&mut self, file: &str, app: Option<&Alias>) -> Arc<str> {
        if let Some(known) = listed(PROGRAMS, file) {
            return known.into();
        }
        let shared = app.and_then(|app| app.program.clone());
        shared.unwrap_or_else(|| {
            let alone = self.app(&AppKey::of_program(None, file));
            alone.program.unwrap_or(alone.name)
        })
    }

    pub(super) fn service(&mut self, name: &str, per_user: bool) -> Arc<str> {
        self.app(&AppKey::of_service(name, per_user)).name
    }

    pub(super) fn person(&mut self, name: &Arc<str>) -> Arc<str> {
        invented("User", self.people.of(name.clone()))
    }

    pub(super) fn computer(&mut self, name: &Arc<str>) -> Arc<str> {
        invented("PC", self.computers.of(name.clone()))
    }

    /// A place in the PC with a temperature.
    pub(super) fn zone(&mut self, name: &Arc<str>) -> Arc<str> {
        invented("Zone", self.zones.of(name.clone()))
    }
}

/// A service of Windows that stays in the recording also while it is stopped.
pub(super) fn is_service_of_windows(name: &str) -> bool {
    listed(SERVICES, name).is_some()
}

/// 1 is A, 26 is Z, and 27 is AA.
fn invented(what: &str, number: u32) -> Arc<str> {
    let mut letters = String::new();
    let mut rest = number;
    while rest > 0 {
        rest -= 1;
        letters.insert(0, char::from(b'A' + (rest % 26) as u8));
        rest /= 26;
    }
    format!("{what}-{letters}").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_name_for_every_number() {
        let name = |number| invented("App", number);
        let names = [1, 2, 26, 27, 52, 53, 702, 703].map(name);
        let expected = ["A", "B", "Z", "AA", "AZ", "BA", "ZZ", "AAA"];
        assert_eq!(names, expected.map(|end| format!("App-{end}").into()));
    }

    #[test]
    fn only_parts_of_windows_keep_their_names() {
        let mut names = Names::default();
        let mut name = |key: AppKey| {
            let alias = names.app(&key);
            (alias.name.to_string(), alias.key.to_string())
        };
        let same = |name: &str, key: &str| (name.to_owned(), key.to_owned());
        assert_eq!(
            name(AppKey::of_service("WUAUSERV", false)),
            same("wuauserv", "svc:wuauserv")
        );
        assert_eq!(
            name(AppKey::of_program(Some("Contoso"), "Explorer.EXE")),
            same("explorer.exe", "exe:?/explorer.exe")
        );
        // The publisher is part of the key, so these are two apps.
        for (publisher, letter) in [("Contoso", "a"), ("Fabrikam", "b"), ("Contoso", "a")] {
            assert_eq!(
                name(AppKey::of_program(Some(publisher), "app.exe")).1,
                format!("exe:?/app-{letter}.exe")
            );
        }
        assert_eq!(
            name(AppKey::of_package("Contoso.App_1234")),
            same("App-C", "pfn:App-C")
        );
        // Windows gives it another number at each sign-in.
        for service in ["ContosoUser_1a2b", "ContosoUser_3c4d"] {
            assert_eq!(
                name(AppKey::of_service(service, true)),
                same("App-D", "svc:App-D")
            );
        }
    }

    #[test]
    fn a_program_is_called_after_its_app() {
        let mut names = Names::default();
        let app = names.app(&AppKey::of_package("Contoso.App_1234"));
        let windows = names.app(&AppKey::of_program(None, "explorer.exe"));
        assert_eq!(&*names.program("main.exe", Some(&app)), "App-A.exe");
        assert_eq!(&*names.program("helper.exe", Some(&app)), "App-A.exe");
        assert_eq!(&*names.program("CONHOST.exe", Some(&app)), "conhost.exe");
        assert_eq!(&*names.program("tool.exe", Some(&windows)), "App-B.exe");
        assert_eq!(&*names.program("tool.exe", None), "App-B.exe");
    }
}
