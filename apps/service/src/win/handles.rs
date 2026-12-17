//! Which files and folders a process has open.
//!
//! Microsoft does not document how to ask for that, so the form of the answer is tried out with a
//! handle of our own first. The name of a file comes from the driver behind it, and not every
//! driver answers: think of a network drive whose PC is gone.

use super::details;
use super::failure;
use super::rights::Rights;
use super::risky::{Answer, Risky};
use crate::os::Failure;
use std::fs::File;
use std::os::windows::io::OwnedHandle;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tasklumen_ipc::bounded::Text;
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::msg::{HandleInfo, HandlePage, Refusal, Reply};
use tasklumen_ipc::win::handle::{own, raw};
use tasklumen_ipc::win::process::Process;
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessHandleInformation};
use windows::Win32::Foundation::{
    DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE, STATUS_INFO_LENGTH_MISMATCH,
};
use windows::Win32::Storage::FileSystem::{
    FILE_NAME_OPENED, FILE_TYPE_DISK, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileType,
    GetFinalPathNameByHandleW, VOLUME_NAME_DOS, VOLUME_NAME_NT,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION,
};

type Name = Text<3072>;

/// How long one name may take.
const PATIENCE: Duration = Duration::from_secs(3);
/// A page ends after this time, also if there is more.
const PAGE: Duration = Duration::from_secs(3);
/// The longest list that we read. A process with more handles than this is ill.
const MOST: usize = 32 * 1024 * 1024;

/// A handle of some process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    handle: u32,
    access: u32,
    /// What it leads to, as a number that Windows chooses when it starts.
    kind: u32,
}

/// One page of [`Reply::Handles`], with the files and folders behind the handle `after`.
pub(super) fn page(
    risky: &Risky,
    rights: &Rights,
    id: ProcId,
    after: u32,
) -> Result<Reply, Failure> {
    let files = kind_of_files().ok_or(Failure::Unsupported)?;
    let (process, mut open) = rights.act(|| {
        let process = details::open(id, PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION)?;
        let open = list(&process)?;
        Ok((process, open))
    })?;
    open.retain(|open| open.kind == files && open.handle > after);
    open.sort_unstable_by_key(|open| open.handle);
    collect(risky, &open, after, move |handle| name_of(&process, handle))
}

fn collect(
    risky: &Risky,
    open: &[Open],
    after: u32,
    name_of: impl Fn(u32) -> Option<Name> + Send + 'static,
) -> Result<Reply, Failure> {
    let handles: Vec<_> = open.iter().map(|open| open.handle).collect();
    let names = risky.begin(move |answers| {
        for handle in handles {
            if answers.send(name_of(handle)).is_err() {
                return;
            }
        }
    });
    let names = names.ok_or(Failure::Unsupported)?;
    let began = Instant::now();
    let mut page = HandlePage::default();
    let mut last = after;
    for Open { handle, access, .. } in open.iter().copied() {
        let name = match names.next(PATIENCE) {
            Answer::Here(name) => name,
            // This one is left out. The next page begins behind it.
            Answer::Late | Answer::Over => return Ok(page.finish(Some(handle))),
        };
        if let Some(name) = name {
            let fits = page.push(HandleInfo { name, access });
            if !fits.map_err(|_| Failure::Refused(Refusal::CheckFailed))? {
                return Ok(page.finish(Some(last)));
            }
        }
        last = handle;
        if began.elapsed() >= PAGE {
            return Ok(page.finish(Some(last)));
        }
    }
    Ok(page.finish(None))
}

/// The number for files, folders and pipes. It stays the same until Windows restarts. `None`: the
/// list does not have the form that we know.
fn kind_of_files() -> Option<u32> {
    static KIND: OnceLock<u32> = OnceLock::new();
    if KIND.get().is_none() {
        let file = File::open("NUL").ok()?;
        let handle = u32::try_from(raw(&file).0.addr()).ok()?;
        let this = Process::open(std::process::id(), PROCESS_QUERY_INFORMATION).ok()?;
        let open = list(&this).ok()?;
        let ours = open.iter().find(|open| open.handle == handle)?;
        KIND.get_or_init(|| ours.kind);
    }
    KIND.get().copied()
}

/// All handles of a process.
fn list(process: &Process) -> Result<Vec<Open>, Failure> {
    let mut size = 64 * 1024;
    while size <= MOST {
        let mut answer = vec![0_u64; size.div_ceil(8)];
        let mut needed = 0;
        // SAFETY: the process is open, Windows may write as many bytes as `answer` has, and
        // `needed` outlives the call.
        let status = unsafe {
            NtQueryInformationProcess(
                raw(process),
                ProcessHandleInformation,
                answer.as_mut_ptr().cast(),
                u32::try_from(size_of_val(answer.as_slice())).unwrap_or(0),
                &raw mut needed,
            )
        };
        if status.is_ok() {
            return Ok(parse(&answer));
        }
        if status != STATUS_INFO_LENGTH_MISMATCH {
            return Err(Failure::Unsupported);
        }
        // Meanwhile the process can open more.
        let more = (needed as usize).saturating_add(64 * 1024);
        size = more.max(size.saturating_mul(2));
    }
    Err(Failure::Unsupported)
}

/// The number of handles, a reserve, and then five numbers for each handle: the handle, two
/// counters, access and kind, flags.
fn parse(answer: &[u64]) -> Vec<Open> {
    let [count, _, rest @ ..] = answer else {
        return Vec::new();
    };
    let (entries, _) = rest.as_chunks::<5>();
    let entries = entries.iter().take(usize::try_from(*count).unwrap_or(0));
    let open = entries.filter_map(|[handle, _, _, access_and_kind, _]| {
        let [a, b, c, d, kind @ ..] = access_and_kind.to_le_bytes();
        Some(Open {
            handle: u32::try_from(*handle).ok()?,
            access: u32::from_le_bytes([a, b, c, d]),
            kind: u32::from_le_bytes(kind),
        })
    });
    open.collect()
}

/// `None`: it is no file and no folder, it has no name, or it has been closed.
fn name_of(process: &Process, handle: u32) -> Option<Name> {
    let file = copy(process, handle)?;
    // SAFETY: the handle is open during the call. If by now it leads to something else than a
    // file, the answer is another one.
    if unsafe { GetFileType(raw(&file)) } != FILE_TYPE_DISK {
        return None;
    }
    let mut name = vec![0; 32 * 1024];
    // A volume can be in use without a letter. The name is the one with which the file was opened:
    // for another one, Windows may ask another PC.
    for volume in [VOLUME_NAME_DOS, VOLUME_NAME_NT] {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_OPENED.0 | volume.0);
        // SAFETY: the file is open during the call, and the place for its name says its length.
        let length = unsafe { GetFinalPathNameByHandleW(raw(&file), &mut name, flags) };
        if length > 0
            && let Some(name) = name.get(..length as usize)
        {
            return Some(Text::new(&shown(&String::from_utf16_lossy(name))));
        }
    }
    None
}

/// Without the sign for long paths.
fn shown(path: &str) -> String {
    if let Some(path) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{path}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
}

/// Our own handle of the same file, which is good only for questions about it.
fn copy(process: &Process, handle: u32) -> Option<OwnedHandle> {
    let mut copy = HANDLE::default();
    let source = HANDLE(std::ptr::without_provenance_mut(handle as usize));
    // SAFETY: the process is open, and the value for our own process is not closed. If there is
    // no such handle any more, the call fails. `copy` outlives it.
    unsafe {
        DuplicateHandle(
            raw(process),
            source,
            GetCurrentProcess(),
            &raw mut copy,
            0,
            false,
            DUPLICATE_HANDLE_OPTIONS(0),
        )
    }
    .ok()?;
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    unsafe { own(copy, "copy a handle") }.map_err(failure).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tests::Child;
    use std::os::windows::io::AsHandle;
    use std::sync::mpsc::channel;
    use tasklumen_ipc::win::event::Event;
    use tasklumen_ipc::win::{harden, testing};

    fn number(handle: &impl AsHandle) -> u32 {
        u32::try_from(raw(handle).0.addr()).unwrap()
    }

    /// What is on a page, and where the next one begins.
    fn entries(reply: Reply) -> (Vec<(String, u32)>, Option<u32>) {
        let Reply::Handles { items, next } = reply else {
            panic!("{reply:?}");
        };
        let entry = |item: &HandleInfo| (item.name.s.as_str().to_owned(), item.access);
        (items.iter().map(entry).collect(), next)
    }

    fn names(reply: Reply) -> (Vec<String>, Option<u32>) {
        let (entries, next) = entries(reply);
        (entries.into_iter().map(|(name, _)| name).collect(), next)
    }

    #[test]
    fn the_files_of_a_program_are_found_although_it_reads_from_a_pipe() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("ein Name mit ü und 文.txt");
        let output = File::create(&path).unwrap();
        // It waits for its input, and so does everybody who asks for the name of that pipe.
        let child = Child::writing_to(output.into());
        let risky = Risky::default();
        let rights = Rights::of_this_user();
        let (mut found, mut next) = (Vec::new(), Some(0));
        while let Some(after) = next {
            let (entries, more) = entries(page(&risky, &rights, child.id(), after).unwrap());
            found.extend(entries);
            assert!(more.is_none_or(|more| more > after));
            next = more;
        }
        let expected = path.to_str().unwrap().to_lowercase();
        let ours = found
            .iter()
            .filter(|(name, _)| name.to_lowercase() == expected);
        let access: Vec<_> = ours.map(|(_, access)| *access).collect();
        // FILE_GENERIC_WRITE and the right to read attributes.
        assert_eq!(access, [0x12_0196], "{found:?}");
        assert!(
            !found.iter().any(|(name, _)| name.contains("pipe")),
            "{found:?}"
        );

        // Nothing is behind the last one.
        let last = page(&risky, &rights, child.id(), u32::MAX).unwrap();
        assert_eq!(entries(last), (Vec::new(), None));
    }

    #[test]
    fn a_name_that_never_comes_ends_the_page() {
        let risky = Risky::default();
        let open = [4, 8, 12, 16].map(|handle| Open {
            handle,
            access: 0,
            kind: 0,
        });
        let name = |handle: u32| Some(Name::new(&handle.to_string()));
        let (release, wait) = channel::<()>();
        let stuck = move |handle| {
            if handle == 12 {
                assert!(wait.recv().is_err());
            }
            name(handle)
        };
        let reply = collect(&risky, &open, 0, stuck).unwrap();
        let expected = ["4", "8"].map(str::to_owned).to_vec();
        // Whoever goes on there does not meet the same handle again.
        assert_eq!(names(reply), (expected, Some(12)));
        let rest = collect(&risky, &open[3..], 12, name).unwrap();
        assert_eq!(names(rest), (vec!["16".to_owned()], None));
        drop(release);
    }

    #[test]
    fn a_full_page_goes_on_with_the_first_one_that_is_missing() {
        let risky = Risky::default();
        let open = (1..=1000).map(|number| Open {
            handle: number * 4,
            access: 0,
            kind: 0,
        });
        let open: Vec<_> = open.collect();
        let long = |handle: u32| Some(Name::new(&format!("{handle} {}", "x".repeat(5000))));
        let (mut found, mut next) = (Vec::new(), Some(0));
        while let Some(after) = next {
            let rest = open.iter().copied().filter(|open| open.handle > after);
            let rest: Vec<_> = rest.collect();
            let (names, more) = names(collect(&risky, &rest, after, long).unwrap());
            let numbers = names.iter().map(|name| name.split(' ').next().unwrap());
            found.extend(numbers.map(|number| number.parse::<u32>().unwrap()));
            next = more;
        }
        let expected: Vec<_> = open.iter().map(|open| open.handle).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_handle_that_is_closed_meanwhile_does_no_harm() {
        let this = "win::handles::tests::a_handle_that_is_closed_meanwhile_does_no_harm";
        if let Some(end) = testing::child(this) {
            assert!(end.success());
            return;
        }
        // From now on the use of a wrong handle ends the program. The wrong ones of another
        // process must not count.
        harden::forbid_foreign_code().unwrap();
        let child = Child::start();
        let other = Process::open(child.id().pid, PROCESS_DUP_HANDLE).unwrap();
        assert_eq!(name_of(&other, 4_000_000), None);
        // By now it can also be something else than a file.
        let this = Process::open(std::process::id(), PROCESS_DUP_HANDLE).unwrap();
        let event = Event::unnamed().unwrap();
        assert_eq!(name_of(&this, number(&event)), None);
        // An administrator can look at the service itself, whose handles come and go.
        assert_eq!(name_of(&this, 4_000_000), None);
    }

    #[test]
    fn paths_look_as_everywhere_else() {
        assert_eq!(shown(r"\\?\C:\a"), r"C:\a");
        assert_eq!(shown(r"\\?\UNC\server\share\a"), r"\\server\share\a");
        assert_eq!(shown(r"\Device\Mup\a"), r"\Device\Mup\a");
    }
}
