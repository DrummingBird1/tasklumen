//! The one place where our programs create another one.

use crate::win::error::{Context, Result, WinError};
use crate::win::folders::system32;
use crate::win::handle::{own, raw};
use crate::win::process::Process;
use crate::win::token::Token;
use crate::win::wide::{CommandLine, Wide};
use std::ffi::c_void;
use std::fmt;
use std::marker::PhantomData;
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};
use std::path::Path;
use windows::Win32::Foundation::{ERROR_BAD_PATHNAME, HANDLE};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::Threading::{
    CREATE_DEFAULT_ERROR_MODE, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute,
};
use windows::core::PCWSTR;

const WHAT: &str = "start a program";

/// A program that is about to be started. Without more it gets no handle of ours, our environment,
/// and System32 as its folder, so that nothing is loaded from where somebody else has put it.
#[derive(Debug)]
pub struct Start<'a> {
    program: Wide,
    line: Wide,
    folder: Option<Wide>,
    desktop: Option<Wide>,
    environment: Option<&'a Environment>,
    parent: Option<&'a Process>,
    job: Option<BorrowedHandle<'a>>,
    standard: &'a [Option<OwnedHandle>],
    flags: PROCESS_CREATION_FLAGS,
}

impl<'a> Start<'a> {
    pub fn new(program: &Path, arguments: &[&str]) -> Result<Self> {
        let line = arguments
            .iter()
            .fold(CommandLine::new(program)?, CommandLine::arg)
            .finish()?;
        Self::with_command_line(program, line)
    }

    /// The program gets this command line as it is. By custom it begins with the program itself.
    pub fn with_command_line(program: &Path, line: Wide) -> Result<Self> {
        // Windows would look for a name alone in the current folder.
        if !program.is_absolute() {
            return Err(WinError::new(WHAT, ERROR_BAD_PATHNAME));
        }
        Ok(Self {
            program: Wide::new(program)?,
            line,
            folder: Some(Wide::new(system32()?)?),
            desktop: None,
            environment: None,
            parent: None,
            job: None,
            standard: &[],
            flags: CREATE_DEFAULT_ERROR_MODE,
        })
    }

    /// For a command of the user, whose paths count from where he is.
    pub fn in_our_folder(mut self) -> Self {
        self.folder = None;
        self
    }

    /// Where the windows of the user are, and not where we may be.
    pub fn on_the_desktop_of_the_user(mut self) -> Result<Self> {
        self.desktop = Some(Wide::new(r"winsta0\default")?);
        Ok(self)
    }

    pub fn environment(mut self, environment: &'a Environment) -> Self {
        self.environment = Some(environment);
        self
    }

    /// The program gets the rights of `parent` and not ours. It must have been opened with
    /// `PROCESS_CREATE_PROCESS`.
    pub fn child_of(mut self, parent: &'a Process) -> Self {
        self.parent = Some(parent);
        self
    }

    /// The program belongs to this job from its first instruction on.
    pub fn in_job(mut self, job: BorrowedHandle<'a>) -> Self {
        self.job = Some(job);
        self
    }

    /// Input, output and errors, in this order. They must be inheritable, and the program gets no
    /// other handle.
    pub fn standard_handles(mut self, handles: &'a [Option<OwnedHandle>; 3]) -> Self {
        self.standard = handles;
        self
    }

    pub fn flags(mut self, flags: PROCESS_CREATION_FLAGS) -> Self {
        self.flags |= flags;
        self
    }

    pub fn run(self) -> Result<Process> {
        self.create().map(|(process, _)| process)
    }

    /// It exists afterwards, but has not run yet.
    pub fn suspended(self) -> Result<Suspended> {
        let (process, thread) = self.flags(CREATE_SUSPENDED).create()?;
        let same = process.as_handle().try_clone_to_owned().context(WHAT);
        match same {
            Ok(same) => Ok(Suspended {
                process,
                thread,
                end: End(Some(Process::from_handle(same))),
            }),
            Err(error) => {
                let _ = process.terminate(1);
                Err(error)
            }
        }
    }

    fn create(mut self) -> Result<(Process, OwnedHandle)> {
        let parent = self.parent.map(|parent| [raw(parent)]);
        let job = self.job.map(|job| [raw(&job)]);
        let inherited: Vec<HANDLE> = self.standard.iter().flatten().map(raw).collect();
        let attributes = [
            (PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, parent.as_slice()),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, job.as_slice()),
        ];
        let attributes: Vec<(u32, &[HANDLE])> = attributes
            .into_iter()
            .flat_map(|(kind, values)| values.iter().map(move |values| (kind, &values[..])))
            .chain([(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited[..])])
            .filter(|(_, values)| !values.is_empty())
            .collect();
        let attributes = Attributes::new(&attributes)?;

        let mut startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                ..Default::default()
            },
            lpAttributeList: attributes.list,
        };
        if let Some(desktop) = &mut self.desktop {
            startup.StartupInfo.lpDesktop = desktop.pwstr();
        }
        if !inherited.is_empty() {
            let mut handles = self.standard.iter().map(|handle| match handle {
                Some(handle) => raw(handle),
                None => HANDLE::default(),
            });
            let mut next = || handles.next().unwrap_or_default();
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = next();
            startup.StartupInfo.hStdOutput = next();
            startup.StartupInfo.hStdError = next();
        }
        let folder = self.folder.as_ref().map_or(PCWSTR::null(), Wide::pcwstr);
        let environment = self.environment.map(|all| all.0.as_ptr().cast::<c_void>());
        let mut created = PROCESS_INFORMATION::default();
        // SAFETY: the texts end with a 0, and the command line may be written to. The environment
        // has the form that Windows wants, as the flag says in UTF-16. The structure has its whole
        // size, as the other flag says. All of them, and the handles in the attributes, outlive
        // the call.
        unsafe {
            CreateProcessW(
                self.program.pcwstr(),
                Some(self.line.pwstr()),
                None,
                None,
                !inherited.is_empty(),
                self.flags | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                environment,
                folder,
                (&raw const startup).cast::<STARTUPINFOW>(),
                &raw mut created,
            )
        }
        .context(WHAT)?;
        // SAFETY: the call succeeded, so these are two new handles that only we have.
        let (process, thread) =
            unsafe { (own(created.hProcess, WHAT), own(created.hThread, WHAT)) };
        Ok((Process::from_handle(process?), thread?))
    }
}

/// A program that has not run a single instruction yet. If this is dropped, it never will.
#[derive(Debug)]
pub struct Suspended {
    process: Process,
    thread: OwnedHandle,
    end: End,
}

impl Suspended {
    pub fn process(&self) -> &Process {
        &self.process
    }

    pub fn run(self) -> Result<Process> {
        let Self {
            process,
            thread,
            mut end,
        } = self;
        // SAFETY: the thread is open during the call.
        if unsafe { ResumeThread(raw(&thread)) } == u32::MAX {
            return Err(WinError::last(WHAT));
        }
        end.0 = None;
        Ok(process)
    }
}

/// Ends the program that it holds.
#[derive(Debug)]
struct End(Option<Process>);

impl Drop for End {
    fn drop(&mut self) {
        if let Some(process) = &self.0 {
            let _ = process.terminate(1);
        }
    }
}

/// What goes with the start of a program beside the usual fields.
struct Attributes<'a> {
    /// Leads into `_memory`.
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _memory: Vec<u64>,
    /// Windows keeps only pointers to the values.
    _values: PhantomData<&'a [HANDLE]>,
}

impl<'a> Attributes<'a> {
    fn new(attributes: &[(u32, &'a [HANDLE])]) -> Result<Self> {
        let count = u32::try_from(attributes.len()).unwrap_or(u32::MAX);
        let mut size = 0;
        // SAFETY: without a list the call only writes the size that it needs. It also reports an
        // error, and that is no surprise.
        let _ = unsafe { InitializeProcThreadAttributeList(None, count, None, &raw mut size) };
        let mut memory = vec![0_u64; size.div_ceil(size_of::<u64>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
        // SAFETY: the memory has the size that Windows has asked for.
        unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &raw mut size) }
            .context(WHAT)?;
        let new = Self {
            list,
            _memory: memory,
            _values: PhantomData,
        };
        for (kind, values) in attributes {
            // SAFETY: the list has room for this many attributes. The value of each of these kinds
            // is one handle or several in a row, and they live longer than the list.
            unsafe {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    *kind as usize,
                    Some(values.as_ptr().cast()),
                    size_of_val(*values),
                    None,
                    None,
                )
            }
            .context(WHAT)?;
        }
        Ok(new)
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: `new` has made the list, and its memory still lives.
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

/// The environment that Windows gives to the programs of a user when he signs in. Not the one that
/// this process has, because that was chosen by whoever started us.
///
/// Texts of the form `name=value`, in UTF-16, each with a 0 at the end, and another 0 behind the
/// last one.
#[derive(Clone)]
pub struct Environment(Vec<u16>);

/// Not what is in it, because people keep secrets there.
impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Environment")
    }
}

impl Environment {
    /// With a token that was not opened with `TOKEN_DUPLICATE`, only the name of the user is
    /// missing. Administrators may not open the tokens of others with that right.
    pub fn of(token: &Token) -> Result<Self> {
        struct Block(*mut c_void);
        impl Drop for Block {
            fn drop(&mut self) {
                // SAFETY: `CreateEnvironmentBlock` has made it, and nobody else has it.
                let _ = unsafe { DestroyEnvironmentBlock(self.0) };
            }
        }

        let mut block = Block(std::ptr::null_mut());
        // SAFETY: the token is open during the call, and the pointer outlives it.
        unsafe { CreateEnvironmentBlock(&raw mut block.0, Some(raw(token)), false) }
            .context("read the environment of a user")?;
        let mut texts = Vec::new();
        let mut next = PCWSTR(block.0.cast::<u16>().cast_const());
        loop {
            // SAFETY: each text in the block ends with a 0, and the block still lives.
            let text = unsafe { next.as_wide() };
            if text.is_empty() {
                break;
            }
            texts.push(text.to_vec());
            // SAFETY: behind the 0 of this text comes the next one, or the 0 that ends the block.
            next = PCWSTR(unsafe { next.0.add(text.len()).add(1) });
        }
        Ok(Self::from_texts(texts))
    }

    /// With this variable instead of one that has the same name.
    pub fn with(&self, name: &str, value: &str) -> Self {
        let new: Vec<u16> = format!("{name}={value}").encode_utf16().collect();
        let others = self
            .texts()
            .filter(|text| variable(text) != variable(&new))
            .map(<[u16]>::to_vec);
        Self::from_texts(others.chain([new.clone()]).collect())
    }

    fn texts(&self) -> impl Iterator<Item = &[u16]> {
        self.0
            .split(|unit| *unit == 0)
            .filter(|text| !text.is_empty())
    }

    fn from_texts(mut texts: Vec<Vec<u16>>) -> Self {
        // The order that Windows asks for.
        texts.sort_by_cached_key(|text| variable(text));
        let mut all: Vec<u16> = texts
            .into_iter()
            .flat_map(|text| text.into_iter().chain([0]))
            .collect();
        all.push(0);
        if all.len() == 1 {
            all.push(0);
        }
        Self(all)
    }
}

/// The name in `name=value`, in capital letters, because Windows does not distinguish them.
fn variable(text: &[u16]) -> String {
    let name = text.split(|unit| *unit == u16::from(b'=')).next();
    String::from_utf16_lossy(name.unwrap_or_default()).to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::Security::TOKEN_DUPLICATE;
    use windows::Win32::System::Threading::{CREATE_NO_WINDOW, PROCESS_ACCESS_RIGHTS};

    const MINUTE: Option<Duration> = Some(Duration::from_secs(60));

    fn environment() -> Environment {
        let this = Process::current().unwrap();
        Environment::of(&this.token(TOKEN_DUPLICATE).unwrap()).unwrap()
    }

    /// The program that understands commands, without a window.
    fn command<'a>(command: &str) -> Start<'a> {
        let program = system32().unwrap().join("cmd.exe");
        let line = format!(r#"cmd.exe /d /s /c "{command}""#);
        Start::with_command_line(&program, Wide::new(line).unwrap())
            .unwrap()
            .flags(CREATE_NO_WINDOW)
    }

    #[test]
    fn a_new_program_gets_what_was_meant_for_it() {
        let folder = tempfile::tempdir().unwrap();
        let (set, place) = (folder.path().join("set"), folder.path().join("place"));
        let environment = environment().with("_TASKLUMEN_TEST", "a b");
        let tell = format!(
            r#"set > "{}" & cd > "{}" & exit 259"#,
            set.display(),
            place.display()
        );
        let program = command(&tell).environment(&environment).run().unwrap();
        assert!(program.wait(MINUTE).unwrap());
        assert_eq!(program.exit_code(), Ok(Some(259)));

        // No message shows the environment, because it may contain secrets.
        let set = fs::read(&set).unwrap();
        let set = String::from_utf8_lossy(&set).to_lowercase();
        assert!(set.contains("\n_tasklumen_test=a b\r\n"));
        assert!(set.contains("\nsystemroot="));
        assert!(set.contains("\nusername="));
        // Cargo has set this one for us.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        assert!(!set.contains("cargo_manifest_dir"));
        let place = fs::read_to_string(&place).unwrap();
        assert!(
            place
                .trim()
                .eq_ignore_ascii_case(system32().unwrap().to_str().unwrap())
        );
    }

    #[test]
    fn a_program_that_was_not_let_go_never_runs() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("trace");
        let trace = format!(r#"echo x > "{}""#, file.display());
        let start = || command(&trace).suspended().unwrap();

        let stopped = start();
        let id = stopped.process().id().unwrap();
        let same = Process::open_exact(id, PROCESS_ACCESS_RIGHTS(0))
            .unwrap()
            .unwrap();
        assert_eq!(same.wait(Some(Duration::from_millis(300))), Ok(false));
        drop(stopped);
        assert_eq!(same.wait(MINUTE), Ok(true));
        assert_eq!(same.exit_code(), Ok(Some(1)));
        assert!(!file.exists());

        let program = start().run().unwrap();
        assert!(program.wait(MINUTE).unwrap());
        assert!(file.exists());
    }

    #[test]
    fn a_job_takes_its_program_along() {
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        // SAFETY: without a name and a security descriptor there is nothing to get wrong.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let job = unsafe { own(job, "a job") }.unwrap();
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job is open, and the structure belongs to the class and outlives the call.
        unsafe {
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        }
        .unwrap();
        let wait = "ping -n 60 127.0.0.1 > nul";
        let program = command(wait).in_job(job.as_handle()).run().unwrap();
        assert_eq!(program.wait(Some(Duration::from_millis(200))), Ok(false));
        drop(job);
        assert_eq!(program.wait(MINUTE), Ok(true));
    }

    #[test]
    fn an_environment_has_the_order_of_windows() {
        let text = |environment: &Environment| String::from_utf16(&environment.0).unwrap();
        let empty = Environment::from_texts(Vec::new());
        assert_eq!(text(&empty), "\0\0");
        let some = empty
            .with("b", "1")
            .with("_x", "")
            .with("A", "=2")
            .with("C", "3");
        assert_eq!(text(&some), "A==2\0b=1\0C=3\0_x=\0\0");
        assert_eq!(text(&some.with("B", "4")), "A==2\0B=4\0C=3\0_x=\0\0");
        // No message shows the environment, because it may contain secrets.
        let whole = environment();
        let same = Environment::from_texts(whole.texts().map(<[u16]>::to_vec).collect());
        assert!(text(&whole) == text(&same));
    }

    #[test]
    fn only_a_whole_path_is_started() {
        let error = Start::new(Path::new("cmd.exe"), &[]).unwrap_err();
        assert!(error.is(ERROR_BAD_PATHNAME));
        let folder = tempfile::tempdir().unwrap();
        let missing = Start::new(&folder.path().join("x.exe"), &["a"]).unwrap();
        assert!(missing.run().unwrap_err().is(ERROR_FILE_NOT_FOUND));
    }

    #[test]
    fn a_program_gets_three_handles_and_no_more() {
        use std::io::Read;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

        let (mut out, theirs) = std::io::pipe().unwrap();
        let (_, other) = std::io::pipe().unwrap();
        for handle in [theirs.as_raw_handle(), other.as_raw_handle()] {
            // SAFETY: the handle is open during the call.
            unsafe {
                SetHandleInformation(HANDLE(handle), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
            }
            .unwrap();
        }
        let standard = [None, Some(OwnedHandle::from(theirs)), None];
        let program = command("echo x").standard_handles(&standard).run().unwrap();
        assert!(program.wait(MINUTE).unwrap());
        drop(standard);
        let mut text = String::new();
        // This would not end if the program still had the handle.
        out.read_to_string(&mut text).unwrap();
        assert_eq!(text.trim(), "x");
    }
}
