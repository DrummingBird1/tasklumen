//! What is read once for each process: its program file, its package and its rights.

use super::{Collect, Entry, proc::running};
use crate::{
    core_windows,
    nt::processes::program_of,
    query::{
        image_meta::{self, ImageMeta},
        path_filter::LocalPath,
    },
    rounds::Turn,
    shared::{Change, Role, Shared},
    win::{
        OrWhy, Process,
        files::device_of,
        own_account,
        pictures::{app_icon, app_name, icon_in},
        refused, system_folder, why,
    },
};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};
use tasklumen_core::model::{
    Collector, Icon, IconOf, Identity, Package, ProcClass, ProcId, Refused, Row, Sig, SignalSet,
    Why,
};
use windows::Win32::{
    Foundation::{ERROR_GEN_FAILURE, ERROR_INVALID_PARAMETER},
    System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Identity,
    role: Role::Worker,
    rows: &[Row::Once],
    signals: SignalSet::EMPTY,
    // It comes with every list of processes, until everybody in it is known.
    changes: &[Change::Processes],
    early: false,
    on_bell: false,
    make: &|| Box::<Identities>::default(),
};

#[derive(Default)]
struct Identities {
    drives: Drives,
    /// What was read from the program files, by their paths. Many processes share one file.
    images: HashMap<Arc<str>, ImageMeta>,
    /// The names of apps for people, by the names that Windows uses.
    apps: HashMap<Arc<str>, Option<Arc<str>>>,
}

impl Collect for Identities {
    fn collect(&mut self, turn: &Turn<'_>) {
        /// Then others get their turn. Somebody can wait for an answer.
        const SLICE: Duration = Duration::from_millis(20);
        let start = Instant::now();
        let shared = turn.shared();
        let Some(sweep) = shared.sweep() else { return };
        let on_screen: HashSet<ProcId> = turn.orders().rows.iter().copied().collect();
        let mut new: Vec<_> = sweep
            .rows
            .iter()
            .filter(|row| shared.identity(row.id).is_none())
            .map(|row| (row.id, row.class))
            .collect();
        new.sort_by_key(|(id, _)| !on_screen.contains(id));
        // Windows does not let us hold them. So their numbers can have gone to others meanwhile.
        let mut loose = Vec::new();
        let mut all_done = true;
        for (id, class) in new {
            if start.elapsed() >= SLICE {
                all_done = false;
                break;
            }
            let read = turn.run(Collector::Identity, || Ok(self.read(id, class)));
            let Some(Ok((identity, held))) = read.map(|reading| reading.data) else {
                return;
            };
            if held {
                shared.keep_identity(id, Arc::new(identity));
            } else {
                loose.push((id, identity));
            }
        }
        if !loose.is_empty() {
            let Some(Ok(still)) = turn.run(Collector::Identity, running).map(|it| it.data) else {
                return;
            };
            // Whoever is missing has ended, and the next list does not ask for it.
            for (id, identity) in loose.into_iter().filter(|(id, _)| still.contains(id)) {
                shared.keep_identity(id, Arc::new(identity));
            }
        }
        if !all_done {
            turn.again(Duration::ZERO);
        } else if self.images.len() > sweep.rows.len().saturating_mul(2) {
            let used = |path: &Arc<str>| {
                let mut all = sweep.rows.iter().filter_map(|row| shared.identity(row.id));
                all.any(|identity| identity.path.as_ref() == Some(path))
            };
            self.images.retain(|path, _| used(path));
        }
    }

    fn rest(&mut self) {
        *self = Self::default();
    }
}

impl Identities {
    /// `true`: the process was open all the time, so everything is about this one.
    fn read(&mut self, id: ProcId, class: ProcClass) -> (Identity, bool) {
        if class != ProcClass::Program {
            // Parts of the kernel, which have no file.
            let mut identity = unknown(Why::AccessDenied);
            identity.core = true;
            return (identity, true);
        }
        let process = match Process::open_same(id, PROCESS_QUERY_LIMITED_INFORMATION) {
            Ok(process) => Some(process),
            // It has ended. This is what Windows says about numbers that nobody has.
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => {
                return (unknown(Why::SourceFailed), true);
            }
            Err(error) => {
                why(&error);
                None
            }
        };
        let path = self.path(id.pid, process.as_ref());
        let mut identity = match &process {
            Some(process) => self.ask(process),
            None => unknown(Why::AccessDenied),
        };
        if let Some(path) = path {
            identity.core = core_windows::is_core(&path, system_folder());
            let image = self.image(&path);
            identity.company = image.company;
            identity.description = image.description;
            identity.path = Some(path);
        }
        (identity, process.is_some())
    }

    fn path(&mut self, pid: u32, process: Option<&Process>) -> Option<Arc<str>> {
        let device = program_of(pid).ok().flatten();
        let path = device.and_then(|device| self.drives.path(&device));
        // This way needs the process to be open, but it also knows drives without a letter.
        path.or_else(|| process?.program().ok()).map(Into::into)
    }

    fn ask(&mut self, process: &Process) -> Identity {
        let app_id: Sig<Option<Arc<str>>> = match process.app_id() {
            Ok(name) => Sig::Value(name.map(Into::into)),
            Err(error) => Sig::Unavailable(why(&error)),
        };
        let package = process.package().or_why().map(|family| {
            let family: Arc<str> = family?.into();
            let app = app_id.value().and_then(|app| app.as_ref());
            let display_name = app.and_then(|app| self.app(app));
            Some(Package {
                family,
                display_name,
            })
        });
        let account = process.account().or_why();
        let own = own_account();
        Identity {
            path: None,
            package: package.into(),
            app_id,
            same_user: match (&account, own) {
                (Ok(account), Some(own)) => Sig::Value(account.user == own.user),
                (Err(why), _) => Sig::Unavailable(*why),
                (_, None) => Sig::Unavailable(Why::SourceFailed),
            },
            elevated: account.map(|account| account.elevated).into(),
            critical: process.is_critical().or_why().into(),
            core: false,
            company: None,
            description: None,
        }
    }

    /// The name of an app for people.
    fn app(&mut self, app_id: &Arc<str>) -> Option<Arc<str>> {
        let name = self.apps.entry(app_id.clone());
        name.or_insert_with(|| {
            let name = app_name(app_id).ok()?;
            // Without a name of its own, Windows gives back the one that was asked for.
            (!name.is_empty() && name != **app_id).then(|| name.into())
        })
        .clone()
    }

    fn image(&mut self, path: &Arc<str>) -> ImageMeta {
        if let Some(known) = self.images.get(path) {
            return known.clone();
        }
        let read = LocalPath::check(path)
            .ok()
            .map(|path| image_meta::read(&path));
        let image = read.and_then(Result::ok).unwrap_or_default();
        self.images.insert(path.clone(), image.clone());
        image
    }
}

fn unknown(why: Why) -> Identity {
    Identity {
        path: None,
        package: Sig::Unavailable(why),
        app_id: Sig::Unavailable(why),
        same_user: Sig::Unavailable(why),
        elevated: Sig::Unavailable(why),
        critical: Sig::Unavailable(why),
        core: false,
        company: None,
        description: None,
    }
}

/// Which drive has which letter.
#[derive(Debug, Default)]
struct Drives {
    /// The name that the kernel uses, and the letter with its colon.
    known: Vec<(String, String)>,
    read_at: Option<Instant>,
}

impl Drives {
    /// From `\Device\HarddiskVolume3\Folder` to `C:\Folder`.
    fn path(&mut self, device: &str) -> Option<String> {
        /// A drive without a letter would ask for them again with each of its programs.
        const PATIENCE: Duration = Duration::from_secs(10);
        if let Some(path) = path_on(&self.known, device) {
            return Some(path);
        }
        if self.read_at.is_some_and(|at| at.elapsed() < PATIENCE) {
            return None;
        }
        self.read_at = Some(Instant::now());
        self.known = ('A'..='Z')
            .filter_map(|letter| Some((device_of(letter).ok()?, format!("{letter}:"))))
            // A letter for a folder is no drive.
            .filter(|(device, _)| !device.starts_with(r"\??\"))
            .collect();
        path_on(&self.known, device)
    }
}

fn path_on(drives: &[(String, String)], path: &str) -> Option<String> {
    let after = |start: &str| {
        let (first, rest) = path.split_at_checked(start.len())?;
        (first.eq_ignore_ascii_case(start) && rest.starts_with('\\')).then_some(rest)
    };
    if let Some(rest) = after(r"\Device\Mup") {
        // A program on another PC. It is only text: nobody opens it.
        return Some(format!(r"\{rest}"));
    }
    drives
        .iter()
        .find_map(|(device, letter)| Some(format!("{letter}{}", after(device)?)))
}

/// Each with the name of its app or its path, and the size.
type Icons = VecDeque<((Arc<str>, u16), Icon)>;

/// The last icons. An icon is asked for again whenever its row comes back to the screen.
static ICONS: Mutex<Icons> = Mutex::new(VecDeque::new());

/// Opens a file only after [`crate::query::path_filter::LocalPath::check`], and keeps the last
/// icons. [`Refused::NotFound`]: the program has none.
pub(crate) fn icon(of: &IconOf, size: u16, shared: &Shared) -> Result<Icon, Refused> {
    /// About 2 MB with the size that a list needs on a sharp screen.
    const KEPT: usize = 256;
    let size = size.clamp(16, 256);
    let identity = match of {
        IconOf::Process(id) => Some(shared.identity(*id).ok_or(Refused::NotFound)?),
        IconOf::Program(_) => None,
    };
    let app = identity.as_ref().and_then(|identity| {
        identity.package.value()?.as_ref()?;
        identity.app_id.value()?.clone()
    });
    let path = match of {
        IconOf::Program(path) => Some(path.clone()),
        IconOf::Process(_) => identity.and_then(|identity| identity.path.clone()),
    };
    let key = app.as_ref().or(path.as_ref()).ok_or(Refused::NotFound)?;
    let key = (key.clone(), size);
    let known = |icons: &Icons| {
        icons
            .iter()
            .find(|(one, _)| *one == key)
            .map(|(_, icon)| icon.clone())
    };
    if let Some(icon) = known(&ICONS.lock()) {
        return Ok(icon);
    }
    let from_app = app.and_then(|app| app_icon(&app, size).ok());
    let icon = match from_app {
        Some(icon) => icon,
        None => {
            let path = LocalPath::check(&path.ok_or(Refused::NotFound)?)?;
            let icon = icon_in(path.as_str(), size);
            icon.map_err(|why| match why {
                Why::AccessDenied => Refused::AccessDenied,
                _ => refused(&ERROR_GEN_FAILURE.into()),
            })?
            .ok_or(Refused::NotFound)?
        }
    };
    let mut icons = ICONS.lock();
    if icons.len() >= KEPT {
        icons.pop_front();
    }
    icons.push_back((key, icon.clone()));
    Ok(icon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{Apartment, own_process};

    #[test]
    fn a_path_of_the_kernel_gets_its_letter() {
        let drives = [
            (r"\Device\HarddiskVolume3", "C:"),
            (r"\Device\HarddiskVolume30", "D:"),
        ]
        .map(|(device, letter)| (device.to_owned(), letter.to_owned()));
        let path = |path| path_on(&drives, path);
        assert_eq!(
            path(r"\Device\HarddiskVolume3\a\b.exe").unwrap(),
            r"C:\a\b.exe"
        );
        assert_eq!(
            path(r"\device\harddiskvolume30\b.exe").unwrap(),
            r"D:\b.exe"
        );
        assert_eq!(path(r"\Device\HarddiskVolume4\b.exe"), None);
        assert_eq!(
            path(r"\Device\Mup\server\share\b.exe").unwrap(),
            r"\\server\share\b.exe"
        );
        assert_eq!(path(""), None);
    }

    #[test]
    fn this_process_is_known_completely() {
        let own = own_process().unwrap();
        let (identity, held) = Identities::default().read(own, ProcClass::Program);
        assert!(held);
        let path = std::env::current_exe().unwrap();
        let path = path.to_str().unwrap();
        assert!(identity.path.unwrap().eq_ignore_ascii_case(path));
        assert_eq!(identity.same_user, Sig::Value(true));
        assert_eq!(identity.critical, Sig::Value(false));
        assert_eq!(identity.package, Sig::Value(None));
        assert!(identity.elevated.value().is_some() && !identity.core);
        // The same number at another time is somebody else.
        let other = ProcId {
            start: own.start + 1,
            ..own
        };
        let (identity, _) = Identities::default().read(other, ProcClass::Program);
        assert_eq!(identity, unknown(Why::SourceFailed));
    }

    #[test]
    fn the_processes_of_this_pc_have_paths_and_the_core_is_found() {
        let _com = Apartment::enter();
        let mut identities = Identities::default();
        let list = crate::nt::processes::ProcessList::default()
            .read(tasklumen_core::model::Mono(0))
            .unwrap();
        let mut programs = 0;
        let (mut with_path, mut core) = (0, HashSet::new());
        for row in list
            .rows
            .iter()
            .filter(|row| row.class == ProcClass::Program)
        {
            let (identity, _) = identities.read(row.id, row.class);
            programs += 1;
            with_path += u32::from(identity.path.is_some());
            // Windows does not mark every one of them critical: on GitHub's machines lsass and
            // LsaIso are not. The list of the core protects them anyway.
            if identity.core {
                core.insert(row.name.to_lowercase());
            }
        }
        // Some can end meanwhile.
        assert!(with_path * 10 > programs * 8, "{with_path} of {programs}");
        assert!(
            core.contains("csrss.exe") && core.contains("lsass.exe"),
            "{core:?}"
        );
    }
}
