//! Which programs keep a file or a folder open.

use super::{Asked, failed, path_filter::LocalPath};
use crate::{
    collect::proc::running,
    late::lockers::users_of,
    scan::Line,
    win::{Look, files::full_path, handles::Cage, refused, system_folder},
};
use parking_lot::Mutex;
use std::{
    fs,
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tasklumen_core::model::{Consumer, Found, Locker, Lockers, ProcId, Refused};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// [`Found::Lockers`]. The search can take seconds, so it shows what it has with
/// [`Asked::so_far`], and stops when nobody waits any more. `network_ok`: the user agreed to ask
/// another PC. `below`: also files somewhere in the folder.
pub(super) fn find(
    path: &str,
    network_ok: bool,
    below: bool,
    asked: &Asked<'_>,
) -> Result<Found, Refused> {
    let local = match LocalPath::check(path) {
        Ok(path) => path,
        Err(Refused::LeavesThisPc { .. }) if network_ok => return elsewhere(path),
        Err(refused) => return Err(refused),
    };
    let path = local.as_str();
    let is_folder = fs::metadata(path).is_ok_and(|it| it.is_dir());
    let mut all = Lockers {
        found: if is_folder { Vec::new() } else { known(path) },
        complete: false,
    };
    // Windows itself knows everybody, but not whether they are in the way.
    let users = Look::open(path).map_err(|error| refused(&error))?.users();
    match users {
        Ok(users) => {
            // This list comes later, so a number in it can only belong to somebody else if the
            // process has ended in between.
            let running = running().map_err(failed)?;
            all.complete = true;
            // This question has the file open itself.
            for pid in users.into_iter().filter(|pid| *pid != std::process::id()) {
                match running.iter().find(|id| id.pid == pid) {
                    Some(id) => add(&mut all.found, *id, path),
                    None => all.complete = false,
                }
            }
        }
        // Some file systems do not know it. Then the answer is what there is already.
        Err(why) if is_folder && !below => return Err(failed(why)),
        Err(_) => {}
    }
    // A program that asks for itself must not start others.
    let may_search = asked.question.consumer != Consumer::Mcp;
    if is_folder && below {
        all.complete = false;
        if may_search {
            asked.so_far(Found::Lockers(all.clone()));
            search_below(path, &mut all, asked);
        }
    }
    Ok(Found::Lockers(all))
}

/// The file lies on another PC, so only programs on this one can be found.
fn elsewhere(path: &str) -> Result<Found, Refused> {
    let path = full_path(path).map_err(|error| refused(&error))?;
    let users = users_of(&path).map_err(failed)?;
    Ok(Found::Lockers(Lockers {
        found: users.into_iter().map(|user| locker(user, &path)).collect(),
        complete: false,
    }))
}

/// What the Restart Manager finds. It is right, but it can miss somebody.
fn known(path: &str) -> Vec<Locker> {
    let users = users_of(path).unwrap_or_default().into_iter();
    users.map(|user| locker(user, path)).collect()
}

fn locker(user: crate::late::lockers::User, path: &str) -> Locker {
    Locker {
        proc: user.proc,
        file: path.into(),
        service: user.service.map(Into::into),
        likely: false,
    }
}

fn add(found: &mut Vec<Locker>, proc: ProcId, file: &str) {
    let is_known = |one: &Locker| one.proc == proc && *one.file == *file;
    if !found.iter().any(is_known) {
        found.push(Locker {
            proc,
            file: file.into(),
            service: None,
            likely: true,
        });
    }
}

/// Lets `tl __scan` search, and takes what it finds in time.
fn search_below(folder: &str, all: &mut Lockers, asked: &Asked<'_>) {
    const TIME: Duration = Duration::from_secs(3);
    const MEMORY: usize = 256 << 20;
    /// How often the user sees more.
    const STEP: Duration = Duration::from_millis(250);
    /// The last one. Windows cannot always end it at once, and there must not be many of them.
    static LAST: Mutex<Option<Child>> = Mutex::new(None);
    let mut last = LAST.lock();
    if last
        .as_mut()
        .is_some_and(|child| !matches!(child.try_wait(), Ok(Some(_))))
    {
        return;
    }
    let Ok(cage) = Cage::new(MEMORY) else { return };
    let Some(mut child) = start(folder) else {
        return;
    };
    if cage.hold(&child).is_err() {
        let _ = child.kill();
        *last = Some(child);
        return;
    }
    let pid = child.id();
    let (send, lines) = mpsc::channel();
    if let Some(output) = child.stdout.take() {
        let read = move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Some(line) = Line::read(&line)
                    && send.send(line).is_err()
                {
                    return;
                }
            }
        };
        // It ends together with the process.
        let _ = thread::Builder::new().name("open files".into()).spawn(read);
    }
    let begin = Instant::now();
    let (mut shown, mut count) = (begin, all.found.len());
    while begin.elapsed() < TIME && asked.still_wanted() {
        match lines.recv_timeout(STEP) {
            // The search itself looks into the folder too.
            Ok(Line::Found(id, _)) if id.pid == pid => {}
            Ok(Line::Found(id, rest)) if rest.is_empty() => add(&mut all.found, id, folder),
            Ok(Line::Found(id, rest)) => {
                let folder = folder.trim_end_matches('\\');
                add(&mut all.found, id, &format!(r"{folder}\{rest}"));
            }
            Ok(Line::End(complete)) => {
                all.complete = complete;
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if shown.elapsed() >= STEP && all.found.len() > count {
            (shown, count) = (Instant::now(), all.found.len());
            asked.so_far(Found::Lockers(all.clone()));
        }
    }
    drop(cage);
    *last = Some(child);
}

/// `tl.exe` lies beside every program of Tasklumen.
fn start(folder: &str) -> Option<Child> {
    let program = std::env::current_exe().ok()?.with_file_name("tl.exe");
    Command::new(program)
        .arg("__scan")
        .arg(folder)
        .current_dir(system_folder())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        shared::{Question, Shared},
        win::{Clock, own_process},
    };
    use std::process::Stdio;
    use tasklumen_core::model::{Arch, Query, RequestId, Speed, Statics};

    fn ask(path: &str) -> Result<Lockers, Refused> {
        let statics = Statics::at_start(26_100, 0, Arch::X64, 4);
        let shared = Shared::new(Clock::Windows, statics, Speed::Normal).unwrap();
        let question = Question {
            id: RequestId(1),
            consumer: Consumer::Window,
            query: Query::FileLockers {
                path: path.into(),
                network_ok: false,
                below: false,
            },
        };
        let asked = Asked {
            question: &question,
            shared: &shared,
        };
        match find(path, false, false, &asked)? {
            Found::Lockers(lockers) => Ok(lockers),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn who_has_a_file_or_a_folder_open_is_found() {
        let folder = std::env::temp_dir().join(format!("tasklumen-lock-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("open.txt");
        let file = fs::File::create(&path).unwrap();
        // Another program that works in this folder, and has the file as its output.
        let mut other = Command::new(format!(r"{}\more.com", system_folder()))
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(file.try_clone().unwrap())
            .spawn()
            .unwrap();
        let in_file = ask(path.to_str().unwrap()).unwrap();
        let in_folder = ask(folder.to_str().unwrap()).unwrap();
        other.kill().unwrap();
        other.wait().unwrap();
        drop(file);
        fs::remove_dir_all(&folder).unwrap();
        let has = |all: &Lockers, pid: u32| all.found.iter().any(|one| one.proc.pid == pid);
        assert!(has(&in_file, other.id()), "{in_file:?}");
        // The Restart Manager names this process too, with its true start.
        let own = own_process().unwrap();
        assert!(
            in_file
                .found
                .iter()
                .any(|one| one.proc == own && !one.likely)
        );
        assert!(has(&in_folder, other.id()), "{in_folder:?}");
        assert!(in_folder.complete && !has(&in_folder, own.pid));
        assert_eq!(ask(path.to_str().unwrap()), Err(Refused::NotFound));
        assert!(matches!(
            ask(r"\\server\share\a.txt"),
            Err(Refused::LeavesThisPc { .. })
        ));
    }
}
