//! Plays `tasklumen.exe` in the tests of the launcher, of setup and of the updater, because the
//! real app takes very long to build. The tests put it into the folder of a version under that
//! name.
//!
//! To other programs it looks like the app. It is the one Tasklumen of its session and answers on
//! the channel of a running instance, it has the window that setup asks to close, and it knows
//! these words: `--selfcheck`, `--tray`, `--ready`, `--replacement-test` and `--uninstall`. Its
//! version is the one of its folder, `app-<version>`, so the same file can be the old and the new
//! version of one test.
//!
//! A file `stand-in.txt` beside it makes it a bad version. Its text is one of these words:
//!
//! | word | what is wrong |
//! |---|---|
//! | `crash` | it ends with an error at once, also with `--selfcheck` |
//! | `hang` | it starts and does nothing: no window, no answer |
//! | `blind` | its window is there, but it cannot read the processes |
//! | `stay` | it does not close when setup asks |
//!
//! Nothing that it does can be seen on the screen, and where the app would open Windows Task
//! Manager, it only returns the code for that. It ends by itself after ten minutes, and a bad one
//! as soon as that file is gone.
//!
//! So that a test on a PC with a real Tasklumen does not meet that one, a file
//! `stand-in-instance.txt` beside it has the name under which it is the only one.
//!
//! With the name `Taskmgr.exe` it plays Windows Task Manager: it creates the file `opened.txt`
//! beside itself and ends.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    let code = win::run().unwrap_or(1);
    std::process::exit(code.cast_signed());
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod win {
    use std::path::Path;
    use std::time::{Duration, Instant};
    use std::{env, fs, process, thread};
    use tasklumen_ipc::bounded::{BStr, BVec};
    use tasklumen_ipc::ids::Nonce;
    use tasklumen_ipc::instance::{AppReply, AppRequest, AppStatus, Input, Surface, Why};
    use tasklumen_ipc::names::{arg, exit, file, object, window_class};
    use tasklumen_ipc::verdict::{VerdictState, VerdictWire};
    use tasklumen_ipc::version::AppVersion;
    use tasklumen_ipc::win::error::{Context, Result, WinError};
    use tasklumen_ipc::win::event::Event;
    use tasklumen_ipc::win::instance::{Handover, claim_at, hand_over_at};
    use tasklumen_ipc::win::shell::inbox;
    use tasklumen_ipc::win::wide::Wide;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostQuitMessage,
        RegisterClassW, WINDOW_EX_STYLE, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW,
        WS_OVERLAPPED,
    };
    use windows::core::PCWSTR;

    const LIFE: Duration = Duration::from_secs(600);

    pub(crate) fn run() -> Result<u32> {
        let program = env::current_exe().context("find this program")?;
        let folder = program.parent().unwrap_or(&program);
        if program.ends_with(file::TASK_MANAGER) {
            fs::write(folder.join("opened.txt"), "").context("play Windows Task Manager")?;
            return Ok(exit::OK);
        }

        let words: Vec<String> = env::args_os()
            .skip(1)
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        let has = |word: &str| words.iter().any(|found| found == word);
        let nonce_after = |word: &str| -> Option<Nonce> {
            let place = words.iter().position(|found| found == word)?;
            words.get(place + 1)?.parse().ok()
        };

        let flaw = folder.join("stand-in.txt");
        let is_bad = flaw.exists();
        thread::spawn(move || {
            let begin = Instant::now();
            while begin.elapsed() < LIFE && (!is_bad || flaw.exists()) {
                thread::sleep(Duration::from_millis(100));
            }
            process::exit(99);
        });
        let flaw = beside(folder, "stand-in.txt").unwrap_or_default();
        if flaw == "crash" {
            return Ok(1);
        }
        if has(arg::SELF_CHECK) || has(arg::UNINSTALL) {
            return Ok(exit::OK);
        }
        if let Some(nonce) = nonce_after(arg::REPLACEMENT_TEST) {
            inbox::test_replacement(nonce, Duration::from_secs(5))?;
            return Ok(exit::OK);
        }
        if flaw == "hang" {
            thread::sleep(LIFE);
        }

        let name = beside(folder, "stand-in-instance.txt");
        let name = name.as_deref().unwrap_or(object::INSTANCE);
        let version = folder.file_name().and_then(|name| name.to_str());
        let version = version
            .and_then(AppVersion::of_folder)
            .or_else(|| AppVersion::this().ok());
        let version = version.ok_or(WinError::last("find the version of this program"))?;
        let ready = nonce_after(arg::READY);

        let mut instance = loop {
            if let Some(instance) = claim_at(name, &version)? {
                break instance;
            }
            if has(arg::TRAY) {
                return Ok(exit::OK);
            }
            match hand_over_at(name, None, ready)? {
                Handover::Done => return Ok(exit::OK),
                Handover::NoWindow => return Ok(exit::OPENED_WINDOWS_TASK_MANAGER),
                Handover::Gone => {}
            }
        };
        let blind = flaw == "blind";
        let mut surface = if has(arg::TRAY) {
            Surface::Hidden
        } else {
            Surface::Visible
        };
        open_window(flaw == "stay")?;
        instance.serve(move |request| {
            Some(match request {
                AppRequest::Show { ready, .. } => {
                    surface = Surface::Visible;
                    ready.into_iter().for_each(tell);
                    AppReply::Shown
                }
                AppRequest::Why => AppReply::Why(Box::new(verdict())),
                AppRequest::Status => AppReply::Status(status(&version, blind, surface)),
            })
        })?;
        ready.into_iter().for_each(tell);
        wait_for_the_end();
        Ok(exit::OK)
    }

    fn beside(folder: &Path, name: &str) -> Option<String> {
        let text = fs::read_to_string(folder.join(name)).ok()?;
        Some(text.trim().to_owned())
    }

    /// The window is there.
    fn tell(ready: Nonce) {
        if let Ok(Some(event)) = Event::open(&object::ready(ready)) {
            let _ = event.set();
        }
    }

    fn verdict() -> VerdictWire {
        VerdictWire {
            state: VerdictState::Checking,
            early: false,
            ended: false,
            headline: None,
            also: BVec::new(),
            missing: BVec::new(),
        }
    }

    fn status(version: &AppVersion, blind: bool, surface: Surface) -> AppStatus {
        let processes = if blind {
            Input::Unavailable(Why::SourceFailed)
        } else {
            Input::Value
        };
        AppStatus {
            // A version is never longer.
            version: BStr::new(version.as_str()).unwrap_or_default(),
            processes,
            cpu: Input::Value,
            memory: Input::Value,
            surface,
            stretched: BVec::new(),
            failed: BVec::new(),
        }
    }

    /// The one to which setup sends its messages. Nobody ever sees it.
    fn open_window(stays: bool) -> Result<()> {
        let what = "open the window";
        let class = Wide::new(window_class::NOTIFY)?;
        // SAFETY: without a name this is the program itself.
        let module = unsafe { GetModuleHandleW(None) }.context(what)?;
        let kind = WNDCLASSW {
            lpfnWndProc: Some(if stays { handle_and_stay } else { handle }),
            hInstance: module.into(),
            lpszClassName: class.pcwstr(),
            ..Default::default()
        };
        // SAFETY: the structure and the name in it outlive the call.
        if unsafe { RegisterClassW(&raw const kind) } == 0 {
            return Err(WinError::last(what));
        }
        // SAFETY: the class exists, and its name ends with a 0.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.pcwstr(),
                PCWSTR::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .context(what)?;
        Ok(())
    }

    unsafe extern "system" fn handle(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    // SAFETY: the call has no conditions.
                    unsafe { PostQuitMessage(0) };
                }
                LRESULT(0)
            }
            // SAFETY: these are the values that Windows has passed.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    /// Says yes and goes on.
    unsafe extern "system" fn handle_and_stay(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => LRESULT(0),
            // SAFETY: these are the values that Windows has passed.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    fn wait_for_the_end() {
        let mut message = MSG::default();
        // SAFETY: the message outlives the call.
        while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
            // SAFETY: as above.
            unsafe { DispatchMessageW(&raw const message) };
        }
    }
}
