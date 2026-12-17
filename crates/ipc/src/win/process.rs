//! Other programs: which one it is, whose it is, and whether it still runs.

use super::error::{Context, Result, WinError};
use super::folders::system32;
use super::handle::{Com, own, raw};
use super::token::Token;
use super::wait::wait_any;
use super::wide::{CommandLine, Wide, from_units};
use crate::ids::ProcId;
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{
    ERROR_BAD_PATHNAME, ERROR_CANCELLED, ERROR_INSUFFICIENT_BUFFER, FILETIME, HWND,
};
use windows::Win32::Security::TOKEN_ACCESS_MASK;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessId, GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PWSTR, w};

/// While this exists, Windows gives the number of the process to no other one, even after its end.
#[derive(Debug)]
pub struct Process(OwnedHandle);

impl Process {
    /// With `rights` beside those that the functions below need.
    ///
    /// Windows uses numbers again. Whoever got one from somewhere else takes
    /// [`Process::open_exact`] or compares [`Process::id`].
    pub fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self> {
        let what = "open a process";
        let rights = rights | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: the call has no conditions.
        let process = unsafe { OpenProcess(rights, false, pid) }.context(what)?;
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(process, what) }.map(Self)
    }

    /// `None`: the number belongs to another process now, so this one has ended.
    pub fn open_exact(id: ProcId, rights: PROCESS_ACCESS_RIGHTS) -> Result<Option<Self>> {
        let process = Self::open(id.pid, rights)?;
        Ok((process.id()? == id).then_some(process))
    }

    pub fn current() -> Result<Self> {
        Self::open(std::process::id(), PROCESS_ACCESS_RIGHTS(0))
    }

    /// For a process that was just created, or whose handle came from a call of Windows.
    pub fn from_handle(handle: OwnedHandle) -> Self {
        Self(handle)
    }

    /// Windows asks for an administrator and starts `program` with his rights. This returns when
    /// he has answered: `None` if he said no.
    ///
    /// The question belongs to `window`. Without one it may stay behind other windows.
    pub fn start_as_administrator(
        program: &Path,
        arguments: &[&str],
        window: Option<HWND>,
    ) -> Result<Option<Self>> {
        let what = "start a program as administrator";
        // Windows would look for a name alone in folders that belong to the user.
        if !program.is_absolute() {
            return Err(WinError::new(what, ERROR_BAD_PATHNAME));
        }
        let program = Wide::new(program)?;
        let arguments = arguments
            .iter()
            .fold(CommandLine::without_program(), CommandLine::arg)
            .finish()?;
        let folder = Wide::new(system32()?)?;
        let mut order = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // With a handle, before the call returns, and without messages from Windows.
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: window.unwrap_or_default(),
            lpVerb: w!("runas"),
            lpFile: program.pcwstr(),
            lpParameters: arguments.pcwstr(),
            lpDirectory: folder.pcwstr(),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _com = Com::new()?;
        // SAFETY: the structure has its size, and all texts in it end with a 0 and outlive the
        // call.
        match unsafe { ShellExecuteExW(&raw mut order) }.context(what) {
            // SAFETY: the call succeeded, so this is a new handle that only we have.
            Ok(()) => unsafe { own(order.hProcess, what) }.map(|process| Some(Self(process))),
            Err(error) if error.is(ERROR_CANCELLED) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn id(&self) -> Result<ProcId> {
        let mut times = [FILETIME::default(); 4];
        let [start, end, kernel, user] = &mut times;
        // SAFETY: the process is open during the call, and the four times outlive it.
        unsafe { GetProcessTimes(raw(self), start, end, kernel, user) }
            .context("read the start time of a process")?;
        Ok(ProcId {
            pid: self.pid(),
            start: u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime),
        })
    }

    fn pid(&self) -> u32 {
        // SAFETY: the process is open during the call.
        unsafe { GetProcessId(raw(self)) }
    }

    /// The full path of the program, as it was at its start.
    pub fn image(&self) -> Result<PathBuf> {
        let what = "read the path of a program";
        // First a size that is enough for nearly every path, then the longest one that Windows
        // knows.
        for size in [1024, 32_768] {
            let mut path = vec![0_u16; size as usize];
            let mut length = size;
            // SAFETY: the process is open during the call, and Windows may write as many
            // characters as `path` has.
            let result = unsafe {
                QueryFullProcessImageNameW(
                    raw(self),
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &raw mut length,
                )
            };
            match result.context(what) {
                Ok(()) => return Ok(PathBuf::from(from_units(&path))),
                Err(error) if error.is(ERROR_INSUFFICIENT_BUFFER) => {}
                Err(error) => return Err(error),
            }
        }
        Err(WinError::new(what, ERROR_INSUFFICIENT_BUFFER))
    }

    /// The Windows session: the one of the services is 0, and each signed-in user has another one.
    pub fn session(&self) -> Result<u32> {
        let mut session = 0;
        // SAFETY: the number outlives the call.
        unsafe { ProcessIdToSessionId(self.pid(), &raw mut session) }
            .context("read the session of a process")?;
        Ok(session)
    }

    /// With `rights` beside `TOKEN_QUERY`.
    pub fn token(&self, rights: TOKEN_ACCESS_MASK) -> Result<Token> {
        Token::of_process(self, rights)
    }

    /// Whether it ended before the time was over. `None` waits for ever.
    pub fn wait(&self, timeout: Option<Duration>) -> Result<bool> {
        Ok(wait_any(&[self.as_handle()], timeout)?.is_some())
    }

    pub fn is_running(&self) -> Result<bool> {
        Ok(!self.wait(Some(Duration::ZERO))?)
    }

    /// `None`: it still runs.
    pub fn exit_code(&self) -> Result<Option<u32>> {
        // Windows says 259 about a process that still runs, but one can also end with 259.
        if self.is_running()? {
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: the process is open during the call, and `code` outlives it.
        unsafe { GetExitCodeProcess(raw(self), &raw mut code) }
            .context("read the exit code of a process")?;
        Ok(Some(code))
    }

    /// Ends it at once. Only for one that we have started ourselves. It must have been opened with
    /// `PROCESS_TERMINATE`.
    pub fn terminate(&self, code: u32) -> Result<()> {
        // SAFETY: the process is open during the call.
        unsafe { TerminateProcess(raw(self), code) }.context("end a process")
    }
}

impl AsHandle for Process {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::file::FileId;
    use std::process::{Child, Command, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER,
    };
    use windows::Win32::System::Threading::PROCESS_TERMINATE;

    const NONE: PROCESS_ACCESS_RIGHTS = PROCESS_ACCESS_RIGHTS(0);

    /// Ends with 259 as soon as its input ends.
    fn waiting_child() -> Child {
        Command::new("cmd.exe")
            .args(["/d", "/c", "set /p wait= & exit 259"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_process_knows_itself() {
        let this = Process::current().unwrap();
        let id = this.id().unwrap();
        assert_eq!(id.pid, std::process::id());
        // It has started in the last hour. The numbers count from 1601.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let start = id.start / 10_000_000 - 11_644_473_600;
        assert!((now.as_secs() - 3600..=now.as_secs()).contains(&start));

        let image = this.image().unwrap();
        let expected = std::env::current_exe().unwrap();
        assert_eq!(FileId::of_path(&image), FileId::of_path(&expected));
        let facts = this.token(TOKEN_ACCESS_MASK(0)).unwrap().facts().unwrap();
        assert_eq!(this.session(), Ok(facts.session));
        assert!(this.is_running().unwrap());
        assert_eq!(this.exit_code(), Ok(None));

        assert!(Process::open_exact(id, NONE).unwrap().is_some());
        let earlier = ProcId {
            start: id.start - 1,
            ..id
        };
        assert!(Process::open_exact(earlier, NONE).unwrap().is_none());
    }

    #[test]
    fn the_end_of_a_process_is_seen_with_its_code() {
        let mut child = waiting_child();
        let process = Process::open(child.id(), NONE).unwrap();
        assert_eq!(process.wait(Some(Duration::from_millis(1))), Ok(false));
        assert_eq!(process.exit_code(), Ok(None));
        // It was not opened for that.
        assert!(process.terminate(1).unwrap_err().is(ERROR_ACCESS_DENIED));
        drop(child.stdin.take());
        assert_eq!(process.wait(Some(Duration::from_secs(30))), Ok(true));
        assert_eq!(process.exit_code(), Ok(Some(259)));
        child.wait().unwrap();
    }

    #[test]
    fn our_own_child_can_be_ended() {
        let mut child = waiting_child();
        let process = Process::open(child.id(), PROCESS_TERMINATE).unwrap();
        process.terminate(5).unwrap();
        assert_eq!(process.wait(Some(Duration::from_secs(30))), Ok(true));
        assert_eq!(process.exit_code(), Ok(Some(5)));
        child.wait().unwrap();
    }

    #[test]
    fn nobody_is_asked_about_a_program_that_does_not_exist() {
        let folder = tempfile::tempdir().unwrap();
        let start = |program: &Path| {
            let result = Process::start_as_administrator(program, &["--x"], None);
            result.unwrap_err()
        };
        let name = Path::new("tasklumen-missing.exe");
        assert!(start(&folder.path().join(name)).is(ERROR_FILE_NOT_FOUND));
        assert!(start(name).is(ERROR_BAD_PATHNAME));
    }

    #[test]
    fn a_number_without_a_process_is_an_error() {
        // 0 is what Windows shows as "idle", and nobody can open it.
        let error = Process::open(0, NONE).unwrap_err();
        assert!(error.is(ERROR_INVALID_PARAMETER));
    }
}
