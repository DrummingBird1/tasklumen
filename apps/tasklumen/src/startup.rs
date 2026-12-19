//! Whoever asks for a task manager gets one. If this program cannot open its window, Windows Task
//! Manager opens instead, and no process stays behind without a window.

use parking_lot::{Condvar, Mutex};
use std::{panic, thread, time::Duration};
use windows::{
    Win32::{
        Foundation::MAX_PATH,
        System::{
            Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx},
            SystemInformation::GetSystemDirectoryW,
            Threading::{GetCurrentProcess, TerminateProcess},
        },
        UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PCWSTR},
};

/// The exit code of a process that could not open its window.
const NO_WINDOW: u32 = 10;

/// After this time the user gets Windows Task Manager. Our start goes on.
const HELP_AFTER: Duration = Duration::from_secs(5);
/// After this time the start has failed, so that the next one begins from scratch.
const GIVE_UP_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Starting,
    /// Windows Task Manager has to be opened.
    HelpWanted,
    HelpGiven,
    /// The window shows something.
    Settled,
}

static STAGE: Mutex<Stage> = Mutex::new(Stage::Starting);
static CHANGED: Condvar = Condvar::new();

/// Watches the start from now on. Call it on the UI thread, before anything that can fail.
///
/// `open_other` is what the user gets if our window does not come.
pub(crate) fn watch(open_other: fn()) {
    // Both threads exist from the beginning. Windows cannot start a thread while a driver hangs
    // during loading.
    let helper = thread::Builder::new()
        .name("start-helper".into())
        .spawn(move || {
            CHANGED.wait_while(&mut STAGE.lock(), |stage| *stage == Stage::Starting);
            if *STAGE.lock() == Stage::HelpWanted {
                open_other();
                advance(Stage::HelpWanted, Stage::HelpGiven);
            }
        });
    let watchdog = thread::Builder::new()
        .name("start-watchdog".into())
        .spawn(|| {
            if !wait_while(HELP_AFTER, |stage| stage == Stage::Starting) {
                advance(Stage::Starting, Stage::HelpWanted);
            }
            if !wait_while(GIVE_UP_AFTER - HELP_AFTER, |stage| stage != Stage::Settled) {
                end_process(NO_WINDOW);
            }
        });
    if let Err(error) = helper.and(watchdog) {
        // The start itself may still succeed.
        eprintln!("Nothing watches the start: {error}");
    }

    let ui_thread = thread::current().id();
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        report(info);
        if thread::current().id() == ui_thread && *STAGE.lock() != Stage::Settled {
            fail();
        }
    }));
}

/// The window shows something. What goes wrong from now on is not a failed start.
pub(crate) fn settled() {
    *STAGE.lock() = Stage::Settled;
    CHANGED.notify_all();
}

/// Gives the user Windows Task Manager and ends this process.
pub(crate) fn fail() -> ! {
    advance(Stage::Starting, Stage::HelpWanted);
    wait_while(HELP_AFTER, |stage| stage == Stage::HelpWanted);
    end_process(NO_WINDOW)
}

/// Who ends the program.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The user closed it.
    User,
    /// The user signs out, the PC shuts down, or setup replaces the program.
    Windows,
}

/// Saves the history and ends this process, within 3 seconds (`contracts.md` C49). It runs once:
/// whoever comes second waits until the process is gone.
pub(crate) fn end(code: u32, by: Ending) -> ! {
    static ENDING: Mutex<()> = Mutex::new(());
    let _once = ENDING.lock();
    crate::history::close(by == Ending::User, Duration::from_secs(3));
    end_process(code)
}

/// Ends this process at once. The usual way waits for every library to finish, and a graphics
/// driver that hangs would keep the process alive without a window.
pub(crate) fn end_process(code: u32) -> ! {
    // SAFETY: the handle of the current process is always valid.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), code) };
    std::process::abort()
}

pub(crate) fn open_windows_task_manager() {
    let mut folder = [0; MAX_PATH as usize];
    // SAFETY: the function writes at most as many characters as the buffer has.
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    let Some(folder) = folder.get(..length) else {
        return;
    };
    let program = HSTRING::from(format!("{}\\Taskmgr.exe", String::from_utf16_lossy(folder)));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(program.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: this thread belongs to us and uses COM for nothing else. `info` and the text it
    // points to live until the call returns.
    let result = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        ShellExecuteExW(&mut info)
    };
    if let Err(error) = result {
        eprintln!("Windows Task Manager could not be opened: {error}");
    }
}

/// Goes from one stage to the next, unless something else happened in the meantime.
fn advance(from: Stage, to: Stage) {
    let mut stage = STAGE.lock();
    if *stage == from {
        *stage = to;
        CHANGED.notify_all();
    }
}

/// Waits while `condition` holds. Returns whether it ended within the limit.
fn wait_while(limit: Duration, condition: impl Fn(Stage) -> bool) -> bool {
    let mut stage = STAGE.lock();
    !CHANGED
        .wait_while_for(&mut stage, |stage| condition(*stage), limit)
        .timed_out()
        || !condition(*stage)
}
