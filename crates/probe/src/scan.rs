//! The search for open files below a folder.
//!
//! It asks for the name of every open file that this user may see, and Windows never answers that
//! for some pipes. So it runs in a process of its own, which can be ended from outside.

use crate::{
    collect::proc::running,
    query::path_filter::LocalPath,
    win::{
        Look, OrWhy, Process,
        handles::{be_silent, kind_of_files},
    },
};
use std::{
    ffi::OsStr,
    io::{self, Write},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use tasklumen_core::model::{ProcId, Why};
use windows::Win32::System::Threading::{PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION};

/// What the search tells, one line for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// Somebody uses this file. The path begins at the folder, and is empty for the folder itself.
    Found(ProcId, String),
    /// It is over. `false`: not everything could be seen.
    End(bool),
}

impl Line {
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Found(id, rest) => writeln!(out, "file {} {} {rest}", id.pid, id.start),
            Self::End(complete) => writeln!(out, "end {complete}"),
        }?;
        // Whatever comes later, this one has arrived.
        out.flush()
    }

    pub(crate) fn read(line: &str) -> Option<Self> {
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(complete) = line.strip_prefix("end ") {
            return complete.parse().ok().map(Self::End);
        }
        let mut parts = line.strip_prefix("file ")?.splitn(3, ' ');
        let (pid, start) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        Some(Self::Found(ProcId { pid, start }, parts.next()?.into()))
    }
}

/// All that `tl __scan` does. The result goes to the standard output.
pub fn scan_child(folder: &OsStr) -> ExitCode {
    be_silent();
    let search = || {
        let folder = LocalPath::check(folder.to_str()?).ok()?;
        let all = running().ok()?;
        let mut out = io::stdout().lock();
        let tell = |line: Line| line.write(&mut out).is_ok();
        search(&folder, all, tell).ok()
    };
    if search().is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `tell` says whether somebody still listens.
fn search(
    folder: &LocalPath,
    all: Vec<ProcId>,
    mut tell: impl FnMut(Line) -> bool,
) -> Result<(), Why> {
    /// Whoever needs longer for one file will not answer any more.
    const PATIENCE: Duration = Duration::from_millis(150);
    const AT_ONCE: usize = 4;
    /// So many threads may get lost.
    const THREADS: usize = 64;
    let folder = Look::open(folder.as_str()).and_then(|look| look.device_path());
    let folder: Arc<str> = folder.or_why()?.into();
    let (files, mut complete) = open_files(&all, kind_of_files()?);
    let files = Arc::new(files);
    let next = Arc::new(AtomicUsize::new(0));
    let (send, results) = mpsc::channel();
    let start = || {
        let (folder, files, next) = (folder.clone(), files.clone(), next.clone());
        let send = send.clone();
        let work = move || {
            while let Some((id, process, handle)) = files.get(next.fetch_add(1, Ordering::Relaxed))
            {
                let path = process.file_behind(*handle).ok().flatten();
                let rest = path.and_then(|path| Some(below(&folder, &path)?.to_owned()));
                if send.send((*id, rest)).is_err() {
                    return;
                }
            }
        };
        thread::Builder::new().spawn(work).is_ok()
    };
    let mut threads = (0..AT_ONCE).filter(|_| start()).count();
    let mut told = Vec::new();
    let mut answers = 0_usize;
    while answers < files.len() {
        match results.recv_timeout(PATIENCE) {
            Ok((id, rest)) => {
                answers = answers.saturating_add(1);
                let Some(rest) = rest else { continue };
                // Many programs open the same file more than once.
                let line = Line::Found(id, rest);
                if !told.contains(&line) {
                    told.push(line.clone());
                    if !tell(line) {
                        return Ok(());
                    }
                }
            }
            Err(_) => {
                complete = false;
                let all_begun = next.load(Ordering::Relaxed) >= files.len();
                if all_begun || threads >= THREADS || !start() {
                    break;
                }
                threads = threads.saturating_add(1);
            }
        }
    }
    tell(Line::End(complete));
    Ok(())
}

type OpenFile = (ProcId, Arc<Process>, u64);

/// Everything that can be a file. `false`: some processes do not let themselves be asked.
fn open_files(all: &[ProcId], kind: u32) -> (Vec<OpenFile>, bool) {
    let mut files = Vec::new();
    let mut complete = true;
    for id in all {
        let process = Process::open_same(*id, PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION);
        let process = process.map(Arc::new).or_why();
        match process.and_then(|process| Ok((process.handles(kind)?, process))) {
            Ok((handles, process)) => {
                files.extend(handles.into_iter().map(|it| (*id, process.clone(), it)));
            }
            Err(_) => complete = false,
        }
    }
    (files, complete)
}

/// What follows behind the folder. `None`: it is somewhere else.
fn below<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    let mut rest = path.chars();
    for letter in folder.trim_end_matches('\\').chars() {
        let other = rest.next()?;
        if letter != other && !letter.to_lowercase().eq(other.to_lowercase()) {
            return None;
        }
    }
    match rest.as_str() {
        "" => Some(""),
        rest => rest.strip_prefix('\\'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::own_process;
    use std::fs;

    #[test]
    fn only_what_is_in_the_folder_counts() {
        let folder = r"\Device\HarddiskVolume3\Straße";
        assert_eq!(
            below(folder, r"\device\harddiskvolume3\straße\A.txt"),
            Some("A.txt")
        );
        assert_eq!(below(folder, folder), Some(""));
        assert_eq!(
            below(folder, r"\Device\HarddiskVolume3\Straßen\A.txt"),
            None
        );
        assert_eq!(below(folder, r"\Device\HarddiskVolume3"), None);
        // A whole drive ends with a sign of its own.
        assert_eq!(below(r"\Device\X\", r"\Device\X\a"), Some("a"));
    }

    #[test]
    fn lines_survive_the_way() {
        let id = ProcId { pid: 8, start: 9 };
        for line in [
            Line::Found(id, r"a b\c.txt".into()),
            Line::Found(id, String::new()),
            Line::End(false),
        ] {
            let mut out = Vec::new();
            line.write(&mut out).unwrap();
            assert_eq!(Line::read(str::from_utf8(&out).unwrap()), Some(line));
        }
        for wrong in ["", "file", "file 1", "file a 2 x", "end x"] {
            assert_eq!(Line::read(wrong), None, "{wrong}");
        }
    }

    /// Only this process is asked. The test of `tl` asks all of them.
    #[test]
    fn an_open_file_is_found() {
        let folder = std::env::temp_dir().join(format!("tasklumen-scan-{}", std::process::id()));
        fs::create_dir_all(folder.join("inside")).unwrap();
        let file = fs::File::create(folder.join(r"inside\open.txt")).unwrap();
        let own = own_process().unwrap();
        let mut lines = Vec::new();
        let path = LocalPath::check(folder.to_str().unwrap()).unwrap();
        search(&path, vec![own], |line| {
            lines.push(line);
            true
        })
        .unwrap();
        drop(file);
        fs::remove_dir_all(&folder).unwrap();
        assert!(
            lines.contains(&Line::Found(own, r"inside\open.txt".into())),
            "{lines:?}"
        );
        assert!(matches!(lines.last(), Some(Line::End(_))));
    }
}
