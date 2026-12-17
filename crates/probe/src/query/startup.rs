//! The programs that start when the user signs in, and how much they delay it.

use super::{image_meta, path_filter::LocalPath};
use crate::{
    shared::Shared,
    win::{
        own_process,
        pictures::app_name,
        session_of,
        startup::{known_folder, package_folder, shortcut, sign_in_tasks},
        system_folder,
    },
};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::Arc,
};
use tasklumen_core::model::{
    Found, Impact, ProcId, Refused, Sig, StartupItem, StartupSource, Why,
    raw::{RawProc, RawProcs},
};
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type, Value};

/// In units of 100 ns, as Windows counts.
const SECOND: u64 = 10_000_000;

/// What the programs used in the first minutes after the sign-in.
#[derive(Debug, Default)]
pub(crate) struct StartupLog(Mutex<Log>);

#[derive(Debug, Default)]
enum Log {
    /// Nobody has signed in yet.
    #[default]
    Waiting,
    /// Tasklumen was not there at the beginning, so it has nothing to say.
    Missed,
    Open(Measured),
    Closed(Measured),
}

#[derive(Debug, Default)]
struct Measured {
    /// When the desktop started.
    since: u64,
    seen: HashMap<ProcId, Used>,
}

#[derive(Clone, Debug, Default)]
struct Used {
    parent: u32,
    path: Option<Arc<str>>,
    /// In units of 100 ns.
    time: u64,
    /// `None`: this version of Windows does not say it.
    bytes: Option<u64>,
}

impl StartupLog {
    /// The sampler calls it with every list of processes. It has to be quick.
    pub(crate) fn observe(&self, sweep: &RawProcs, shared: &Shared) {
        let mut log = self.0.lock();
        match &*log {
            Log::Missed | Log::Closed(_) => {}
            _ => {
                let session = own_process().and_then(|own| session_of(own.pid));
                let now = crate::win::calendar();
                let path = |id| shared.identity(id).and_then(|it| it.path.clone());
                log.add(&sweep.rows, session.unwrap_or_default(), now, path);
            }
        }
    }

    /// How much this program delayed the start, with everything that it started itself.
    fn impact(&self, program: &str) -> Sig<Impact> {
        let log = self.0.lock();
        let (Log::Open(measured) | Log::Closed(measured)) = &*log else {
            return Sig::Unavailable(Why::NotSampledYet);
        };
        Sig::from_option(measured.impact(program), Why::NotSampledYet)
    }
}

impl Log {
    /// Processes that start later have nothing to do with the sign-in.
    const WATCHED: u64 = 5 * 60 * SECOND;
    /// What a program does after this time is its normal work.
    const COUNTED: u64 = 60 * SECOND;
    /// Whoever comes later has missed programs that have ended already.
    const IN_TIME: u64 = 2 * 60 * SECOND;

    fn add(
        &mut self,
        rows: &[RawProc],
        session: u32,
        now: u64,
        path: impl Fn(ProcId) -> Option<Arc<str>>,
    ) {
        if matches!(self, Self::Waiting) {
            // It starts everything else. A second one can be a window with files.
            let desktop = rows
                .iter()
                .filter(|row| row.session == session)
                .filter(|row| row.name.eq_ignore_ascii_case("explorer.exe"))
                .map(|row| row.id.start)
                .min();
            let Some(since) = desktop else { return };
            *self = if now.saturating_sub(since) <= Self::IN_TIME {
                Self::Open(Measured {
                    since,
                    ..Measured::default()
                })
            } else {
                Self::Missed
            };
        }
        let Self::Open(measured) = self else { return };
        let since = measured.since;
        for row in rows {
            let age = now.saturating_sub(row.id.start);
            let late = row.id.start.saturating_sub(since) > Self::WATCHED;
            if row.session != session || row.id.start <= since || late {
                continue;
            }
            let used = measured.seen.entry(row.id).or_default();
            if used.path.is_none() {
                used.path = path(row.id);
            }
            if age <= Self::COUNTED || used.time == 0 {
                used.parent = row.parent_pid;
                used.time = row.user.0.saturating_add(row.kernel.0);
                let bytes = row.disk.value().copied();
                used.bytes = bytes.map(|disk| disk.read.saturating_add(disk.write));
            }
        }
        let end = Self::WATCHED.saturating_add(Self::COUNTED);
        if now.saturating_sub(since) > end {
            *self = Self::Closed(std::mem::take(measured));
        }
    }
}

impl Measured {
    fn impact(&self, program: &str) -> Option<Impact> {
        let is_it = |used: &Used| {
            let path = used.path.as_ref();
            path.is_some_and(|path| path.eq_ignore_ascii_case(program))
        };
        let first = self.seen.iter().filter(|(_, used)| is_it(used));
        let mut open: Vec<ProcId> = first.map(|(id, _)| *id).collect();
        let mut all = HashSet::new();
        while let Some(id) = open.pop() {
            if all.insert(id) {
                // A number can come back, but a child is never older than its parent.
                let children = self
                    .seen
                    .iter()
                    .filter(|(child, used)| used.parent == id.pid && child.start >= id.start);
                open.extend(children.map(|(child, _)| *child));
            }
        }
        if all.is_empty() {
            return None;
        }
        let used = || all.iter().filter_map(|id| self.seen.get(id));
        let time = used().fold(0_u64, |sum, one| sum.saturating_add(one.time));
        let bytes = used().filter_map(|one| one.bytes);
        let bytes = bytes.fold(0_u64, u64::saturating_add);
        Some(Impact::of(time.div_euclid(SECOND / 1000), bytes))
    }
}

/// [`Found::Startup`], with the impact from [`Shared::startup`].
pub(super) fn items(shared: &Shared) -> Result<Found, Refused> {
    let finder = Finder {
        shared,
        running: running(shared),
    };
    let mut items = Vec::new();
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let run_32 = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    for (root, path, approved, source) in [
        (CURRENT_USER, run, "Run", StartupSource::UserRun),
        (LOCAL_MACHINE, run, "Run", StartupSource::MachineRun),
        (LOCAL_MACHINE, run_32, "Run32", StartupSource::MachineRun32),
    ] {
        items.extend(finder.in_registry(root, path, approved, source));
    }
    for (root, folder, source) in [
        (CURRENT_USER, FOLDERID_Startup, StartupSource::UserFolder),
        (
            LOCAL_MACHINE,
            FOLDERID_CommonStartup,
            StartupSource::CommonFolder,
        ),
    ] {
        if let Ok(folder) = known_folder(&folder) {
            items.extend(finder.in_folder(root, &folder, source));
        }
    }
    items.extend(finder.packages());
    items.extend(finder.tasks());
    Ok(Found::Startup(items))
}

/// Who runs now, by the path of the program in small letters.
fn running(shared: &Shared) -> HashMap<String, ProcId> {
    let sweep = shared.sweep();
    let rows = sweep.iter().flat_map(|sweep| &sweep.rows);
    let paths = rows.filter_map(|row| {
        let path = shared.identity(row.id)?.path.as_ref()?.to_lowercase();
        Some((path, row.id))
    });
    paths.collect()
}

struct Finder<'a> {
    shared: &'a Shared,
    running: HashMap<String, ProcId>,
}

impl Finder<'_> {
    fn item(&self, name: &str, command: &str, source: StartupSource) -> StartupItem {
        let program = program_in(command);
        let image = program.as_ref().map(image_meta::read);
        let path = program.as_ref().map(LocalPath::as_str);
        StartupItem {
            name: name.into(),
            publisher: match image {
                Some(Ok(image)) => Sig::from_option(image.company, Why::NotSupported),
                Some(Err(why)) => Sig::Unavailable(why),
                None => Sig::Unavailable(Why::NotSupported),
            },
            command: command.into(),
            source,
            enabled: Sig::Value(true),
            disabled_at: None,
            running: path.and_then(|path| self.running.get(&path.to_lowercase()).copied()),
            needs_admin: !matches!(
                source,
                StartupSource::UserRun | StartupSource::UserFolder | StartupSource::Package
            ),
            impact: match path {
                Some(path) => self.shared.startup.impact(path),
                None => Sig::Unavailable(Why::NotSampledYet),
            },
        }
    }

    fn in_registry(
        &self,
        root: &Key,
        path: &str,
        approved: &str,
        source: StartupSource,
    ) -> Vec<StartupItem> {
        let Ok(key) = root.open(path) else {
            return Vec::new();
        };
        let Ok(values) = key.values() else {
            return Vec::new();
        };
        let switches = switches(root, approved);
        let item = |(name, value): (String, Value)| {
            let command = match value.ty() {
                Type::String => String::try_from(value).ok()?,
                Type::ExpandString => expanded(&String::try_from(value).ok()?),
                _ => return None,
            };
            // An empty value starts nothing.
            (!command.trim().is_empty()).then_some(())?;
            let mut item = self.item(&name, &command, source);
            apply(&mut item, switches.get(&name));
            Some(item)
        };
        values.filter_map(item).collect()
    }

    fn in_folder(&self, root: &Key, folder: &str, source: StartupSource) -> Vec<StartupItem> {
        // A company can keep the folders of its users on another PC.
        let Ok(folder) = LocalPath::check(folder) else {
            return Vec::new();
        };
        let Ok(files) = fs::read_dir(folder.as_str()) else {
            return Vec::new();
        };
        let switches = switches(root, "StartupFolder");
        let item = |file: fs::DirEntry| {
            let path = file.path();
            let name = file.file_name().into_string().ok()?;
            if name.eq_ignore_ascii_case("desktop.ini") || !file.file_type().ok()?.is_file() {
                return None;
            }
            let path = path.to_str()?;
            let (stem, kind) = name.rsplit_once('.').unwrap_or((&name, ""));
            let command = if kind.eq_ignore_ascii_case("lnk") {
                let link = shortcut(path).ok()?;
                command_of(&expanded(&link.program), &link.arguments)
            } else {
                command_of(path, "")
            };
            let mut item = self.item(stem, &command, source);
            apply(&mut item, switches.get(&name));
            Some(item)
        };
        files.filter_map(|file| item(file.ok()?)).collect()
    }

    fn tasks(&self) -> Vec<StartupItem> {
        let item = |task: crate::win::startup::Task| {
            let command = command_of(&expanded(&task.program), &task.arguments);
            let mut item = self.item(&task.name, &command, StartupSource::ScheduledTask);
            item.enabled = Sig::Value(task.enabled);
            item
        };
        let tasks = sign_in_tasks().unwrap_or_default();
        tasks.into_iter().map(item).collect()
    }

    /// Apps with a package. Windows keeps for each of them what the user has chosen.
    fn packages(&self) -> Vec<StartupItem> {
        const PATH: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
        let Ok(all) = CURRENT_USER.open(PATH) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for family in all.keys().into_iter().flatten() {
            let Ok(package) = all.open(&family) else {
                continue;
            };
            for task in package.keys().into_iter().flatten() {
                let Ok(task) = package.open(&task) else {
                    continue;
                };
                // Other keys in this place hold other things.
                let Ok(state) = task.get_u32("State") else {
                    continue;
                };
                let Some(folder) = package_folder(&family) else {
                    break;
                };
                let (name, program) = app_of(&family, &folder);
                let command = command_of(&program, "");
                let mut item = self.item(&name, &command, StartupSource::Package);
                item.enabled = match state {
                    0 | 1 => Sig::Value(false),
                    2 | 4 => Sig::Value(true),
                    _ => Sig::Unavailable(Why::SourceFailed),
                };
                items.push(item);
            }
        }
        items
    }
}

/// The name of an app for people, and its program, as its package describes them.
fn app_of(family: &str, folder: &str) -> (String, String) {
    let short = family.split('_').next().unwrap_or(family).to_owned();
    let manifest = format!(r"{folder}\AppxManifest.xml");
    let manifest = LocalPath::check(&manifest).ok();
    let manifest = manifest.and_then(|path| fs::read_to_string(path.as_str()).ok());
    let first = manifest
        .as_deref()
        .and_then(|text| text.split_once("<Application "))
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(first, _)| first);
    let Some(first) = first else {
        return (short, folder.to_owned());
    };
    let value = |name: &str| {
        let (_, rest) = first.split_once(&format!("{name}=\""))?;
        Some(rest.split_once('"')?.0)
    };
    let name = value("Id").and_then(|id| app_name(&format!("{family}!{id}")).ok());
    let name = name.filter(|name| !name.contains('!'));
    let program = value("Executable").map(|file| format!(r"{folder}\{file}"));
    (
        name.unwrap_or(short),
        program.unwrap_or_else(|| folder.to_owned()),
    )
}

/// What the user has switched off, by the name of the entry. Microsoft does not document it.
fn switches(root: &Key, kind: &str) -> HashMap<String, Vec<u8>> {
    let path =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{kind}");
    let Ok(key) = root.open(path) else {
        return HashMap::new();
    };
    let values = key.values().into_iter().flatten();
    values.map(|(name, value)| (name, value.to_vec())).collect()
}

/// An even number at the beginning means on. After 4 bytes comes when it was switched off.
fn apply(item: &mut StartupItem, switch: Option<&Vec<u8>>) {
    let Some([first, _, _, _, time @ ..]) = switch.map(Vec::as_slice) else {
        return;
    };
    let enabled = first & 1 == 0;
    item.enabled = Sig::Value(enabled);
    let time = time.first_chunk().map(|time| u64::from_le_bytes(*time));
    item.disabled_at = time.filter(|time| !enabled && *time != 0);
}

fn command_of(program: &str, arguments: &str) -> String {
    let program = program.trim().trim_matches('"');
    let program = if program.contains(' ') {
        format!("\"{program}\"")
    } else {
        program.to_owned()
    };
    format!("{program} {arguments}").trim().to_owned()
}

/// Replaces names such as `%ProgramFiles%`.
fn expanded(text: &str) -> String {
    let mut all = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        all.push_str(before);
        let value = after
            .split_once('%')
            .and_then(|(name, next)| Some((std::env::var(name).ok()?, next)));
        if let Some((value, next)) = value {
            all.push_str(&value);
            rest = next;
        } else {
            all.push('%');
            rest = after;
        }
    }
    all.push_str(rest);
    all
}

/// The program that a command starts, if it is a file on this PC.
fn program_in(command: &str) -> Option<LocalPath> {
    let command = command.trim();
    let file = |path: &str| {
        // A bare name is searched for by Windows. Nearly always it means its own folder.
        let path = if path.contains(['\\', '/']) {
            path.to_owned()
        } else {
            format!(r"{}\{path}", system_folder())
        };
        let is_file = |path: &LocalPath| fs::metadata(path.as_str()).is_ok_and(|it| it.is_file());
        let with_ending = |path: &str| LocalPath::check(path).ok().filter(is_file);
        with_ending(&path).or_else(|| with_ending(&format!("{path}.exe")))
    };
    if let Some(rest) = command.strip_prefix('"') {
        return file(rest.split('"').next()?);
    }
    // Without quotes, nobody knows where the path ends. Windows tries the shortest one first.
    let ends = command.match_indices(' ').map(|(place, _)| place);
    ends.chain([command.len()])
        .take(16)
        .find_map(|end| file(command.get(..end)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{Apartment, Clock};
    use tasklumen_core::model::{Arch, Mono, Speed, Statics, Ticks, raw::RawTransfer};

    #[test]
    fn the_program_is_found_in_its_command() {
        let system = system_folder();
        let found = |command: &str| {
            let path = program_in(command)?;
            Some(path.as_str().rsplit_once('\\')?.1.to_lowercase())
        };
        for command in [
            format!("\"{system}\\cmd.exe\" /c \"a b\""),
            format!("{system}\\cmd.exe /c a b"),
            format!("{system}\\cmd /c"),
            "cmd.exe /c".into(),
            expanded("%SystemRoot%\\System32\\cmd.exe -x"),
        ] {
            assert_eq!(found(&command).as_deref(), Some("cmd.exe"), "{command}");
        }
        assert_eq!(found(r"\\server\share\a.exe -b"), None);
        assert_eq!(found(r"C:\Tasklumen is not here\a.exe"), None);
        assert_eq!(found(""), None);
        assert_eq!(
            expanded("100% %TASKLUMEN_MISSING% %"),
            "100% %TASKLUMEN_MISSING% %"
        );
        assert_eq!(command_of(r"C:\a b\c.exe", "-d"), "\"C:\\a b\\c.exe\" -d");
    }

    #[test]
    fn a_switch_says_whether_and_since_when() {
        let state = |switch: Option<Vec<u8>>| {
            let shared = shared();
            let finder = Finder {
                shared: &shared,
                running: HashMap::new(),
            };
            let mut item = finder.item("x", "x", StartupSource::UserRun);
            apply(&mut item, switch.as_ref());
            (item.enabled, item.disabled_at)
        };
        let on = Sig::Value(true);
        assert_eq!(state(None), (on, None));
        assert_eq!(state(Some(vec![])), (on, None));
        let mut switch = vec![0; 12];
        switch[0] = 6;
        switch[4] = 1;
        assert_eq!(state(Some(switch.clone())), (on, None));
        switch[0] = 3;
        assert_eq!(state(Some(switch.clone())), (Sig::Value(false), Some(1)));
        switch[4] = 0;
        assert_eq!(state(Some(switch)), (Sig::Value(false), None));
    }

    fn shared() -> Shared {
        let statics = Statics::at_start(26_100, 0, Arch::X64, 4);
        Shared::new(Clock::Windows, statics, Speed::Normal).unwrap()
    }

    #[test]
    fn the_programs_of_this_pc_are_listed() {
        let _com = Apartment::enter().unwrap();
        let Ok(Found::Startup(items)) = items(&shared()) else {
            panic!("no list");
        };
        for item in &items {
            assert!(!item.name.is_empty(), "{item:?}");
            assert_eq!(item.impact, Sig::Unavailable(Why::NotSampledYet));
        }
    }

    /// Any real process is a good pattern.
    fn row(pid: u32, start: u64, parent: u32, seconds: u64, bytes: u64) -> RawProc {
        let list = crate::nt::processes::ProcessList::default();
        let mut list = list;
        let mut row = list.read(Mono(0)).unwrap().rows.remove(0);
        row.id = ProcId { pid, start };
        row.parent_pid = parent;
        row.session = 1;
        row.name = if pid == 8 { "Explorer.EXE" } else { "a.exe" }.into();
        (row.user, row.kernel) = (Ticks(seconds * SECOND), Ticks(0));
        row.disk = Sig::Value(RawTransfer {
            read: bytes,
            write: 0,
        });
        row
    }

    #[test]
    fn what_a_program_started_counts_for_it() {
        let begin = 1000 * SECOND;
        let path = |id: ProcId| Some(Arc::from(format!("C:\\{}.exe", id.pid)));
        let mut log = Log::default();
        log.add(&[row(12, begin, 4, 1, 1)], 1, begin, path);
        assert!(matches!(log, Log::Waiting), "nobody has signed in");
        let at = |second: u64| begin + second * SECOND;
        let rows = |seconds| {
            [
                row(8, begin, 4, 50, 0),
                row(12, at(1), 8, seconds, 0),
                row(16, at(2), 12, 0, 4 << 20),
                row(20, at(3), 8, 0, 0),
                // It was there before, and had the same number as a program that came later.
                row(24, at(0) - 1, 12, 50, 0),
            ]
        };
        log.add(&rows(1), 1, at(30), path);
        // Later than a minute after its start, nothing is added.
        log.add(&rows(90), 1, at(100), path);
        let Log::Open(measured) = &log else {
            panic!("{log:?}");
        };
        assert_eq!(measured.seen.len(), 3);
        assert_eq!(measured.impact(r"c:\12.EXE"), Some(Impact::High));
        assert_eq!(measured.impact(r"C:\20.exe"), Some(Impact::Low));
        assert_eq!(measured.impact(r"C:\8.exe"), None);
        assert_eq!(
            measured.seen[&ProcId {
                pid: 12,
                start: at(1)
            }]
                .time,
            SECOND
        );
        log.add(&rows(90), 1, at(400), path);
        assert!(matches!(log, Log::Closed(_)));
        let mut late = Log::default();
        late.add(&rows(1), 1, at(200), path);
        assert!(matches!(late, Log::Missed));
    }
}
