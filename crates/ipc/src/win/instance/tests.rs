use super::*;
use crate::instance::{AppStatus, Input, Surface};
use crate::win::handle::own;
use crate::win::server::Listener;
use crate::win::testing;
use crate::win::wide::Wide;
use std::os::windows::io::OwnedHandle;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use windows::Win32::Foundation::{INVALID_HANDLE_VALUE, LRESULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE, SEC_RESERVE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
    PostQuitMessage, RegisterClassW, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPED,
};

const SECOND: Duration = Duration::from_secs(1);

fn name() -> String {
    format!(r"Local\Tasklumen.Test.{}", random::nonce().unwrap())
}

fn version() -> AppVersion {
    AppVersion::new("1.2.3").unwrap()
}

fn status() -> AppReply {
    AppReply::Status(AppStatus {
        version: crate::bounded::BStr::new("1.2.3").unwrap(),
        processes: Input::Value,
        cpu: Input::Value,
        memory: Input::Value,
        surface: Surface::Hidden,
        stretched: crate::bounded::BVec::new(),
        failed: crate::bounded::BVec::new(),
    })
}

fn running(name: &str) -> Running {
    match find_at(name).unwrap() {
        Found::Running(running) => running,
        other => panic!("{other:?}"),
    }
}

/// A process that does nothing until it is dropped.
struct Other(Child);

impl Other {
    fn new() -> Self {
        let mut command = Command::new("cmd.exe");
        command.args(["/d", "/c", "set /p x="]);
        let command = command.stdin(Stdio::piped()).stdout(Stdio::null());
        Self(command.spawn().unwrap())
    }

    fn process(&self) -> Process {
        Process::open(self.0.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap()
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn there_is_only_one_at_a_time() {
    let name = name();
    assert!(matches!(find_at(&name), Ok(Found::Nobody)));
    let one = claim_at(&name, &version()).unwrap().unwrap();
    assert!(claim_at(&name, &version()).unwrap().is_none());
    let found = running(&name);
    assert_eq!(found.info, one.info);
    assert_eq!(found.info.version, version());
    assert_eq!(found.info.process.pid, std::process::id());
    drop(one);
    assert!(matches!(find_at(&name), Ok(Found::Nobody)));
    assert!(claim_at(&name, &version()).unwrap().is_some());
}

#[test]
fn every_question_gets_its_answer() {
    let name = name();
    let mut one = claim_at(&name, &version()).unwrap().unwrap();
    one.serve(|request| match request {
        AppRequest::Status => Some(status()),
        AppRequest::Show { .. } => Some(AppReply::Shown),
        // As if the window did not react.
        AppRequest::Why => None,
    })
    .unwrap();
    let found = running(&name);
    for _ in 0..3 {
        assert_eq!(found.ask(&AppRequest::Status, SECOND * 10), Ok(status()));
        let hangs = found.ask(&AppRequest::Why, SECOND / 5);
        assert_eq!(hangs, Err(AskError::TimedOut));
    }
    // There is one pipe, and it belongs to this process for good.
    assert!(one.serve(|_| None).is_err());

    // Somebody who connects and says nothing does not keep others away for long.
    let _silent = found.connect(after(SECOND * 10)).unwrap();
    let start = Instant::now();
    assert_eq!(found.ask(&AppRequest::Status, SECOND * 10), Ok(status()));
    assert!(start.elapsed() < SECOND * 5);

    // Nor does somebody who sends what nobody understands.
    let pipe = found.connect(after(SECOND * 10)).unwrap();
    let mut channel = Channel::new(&pipe, Side::Client).unwrap();
    channel.send(vec![0xff; 100]).unwrap();
    let error = loop {
        match channel.receive() {
            Ok(Some(frame)) => panic!("{frame:?}"),
            Ok(None) => _ = wait_any(&[channel.readable()], Some(SECOND * 10)).unwrap(),
            Err(error) => break error,
        }
    };
    assert_eq!(error, Ended::Closed);
    assert_eq!(found.ask(&AppRequest::Status, SECOND * 10), Ok(status()));
}

#[test]
fn one_that_is_not_ready_yet_gets_more_time() {
    let name = name();
    let mut one = claim_at(&name, &version()).unwrap().unwrap();
    let mut found = running(&name);
    // As if it had just started.
    let now = age(ProcId { pid: 0, start: 0 }).as_nanos() / 100;
    found.info.process.start = now as u64;
    let asking = thread::spawn(move || found.ask(&AppRequest::Status, SECOND));
    thread::sleep(SECOND * 2);
    one.serve(|_| Some(status())).unwrap();
    assert_eq!(asking.join().unwrap(), Ok(status()));
}

#[test]
fn nobody_else_gets_the_question() {
    // The pipe belongs to this process, and the entry names another one.
    let other = Other::new();
    let mut info = InstanceInfo {
        version: version(),
        process: other.process().id().unwrap(),
        suffix: random::nonce().unwrap(),
    };
    let user = Token::of_this_process().unwrap().facts().unwrap().user;
    let access = crate::win::sd::instance_pipe(&user);
    let mut listener = Listener::new(&info.pipe_name(), &access).unwrap();
    let waiting = listener.listen().unwrap();
    info.process.start = 0;
    let running = Running {
        info,
        process: other.process(),
    };
    let answer = running.ask(&AppRequest::Status, SECOND);
    assert_eq!(answer, Err(AskError::NotTheInstance));
    let pipe = waiting.accept().unwrap();
    let mut channel = Channel::new(&pipe, Side::Server).unwrap();
    while let Ok(frame) = channel.receive() {
        assert_eq!(frame, None);
        wait_any(&[channel.readable()], Some(SECOND * 10)).unwrap();
    }
}

#[test]
fn one_that_ends_is_gone() {
    let other = Other::new();
    let process = other.process();
    let info = InstanceInfo {
        version: version(),
        process: ProcId {
            start: 0,
            ..process.id().unwrap()
        },
        suffix: random::nonce().unwrap(),
    };
    let running = Running { info, process };
    let show = |running: &Running| running.show(None, None, after(SECOND));
    // It has no pipe, and it is old enough.
    assert_eq!(show(&running), Ok(Handover::NoWindow));
    drop(other);
    let answer = running.ask(&AppRequest::Status, SECOND);
    assert_eq!(answer, Err(AskError::Ended));
    assert_eq!(show(&running), Ok(Handover::Gone));
    assert_eq!(running.close(SECOND), Ok(true));
}

#[test]
fn a_second_start_waits_for_the_window() {
    let name = name();
    let mut one = claim_at(&name, &version()).unwrap().unwrap();
    let (tell, told) = mpsc::channel();
    one.serve(move |request| {
        tell.send(request).unwrap();
        Some(AppReply::Shown)
    })
    .unwrap();
    let asked = || match told.recv().unwrap() {
        AppRequest::Show { page, ready } => (page, ready.unwrap()),
        other => panic!("{other:?}"),
    };

    // A launcher waits for the event, so the second start is done at once.
    let nonce = random::nonce().unwrap();
    assert_eq!(hand_over_at(&name, None, Some(nonce)), Ok(Handover::Done));
    assert_eq!(asked(), (None, nonce));

    let found = running(&name);
    let late = found.show(None, None, after(SECOND));
    assert_eq!(late, Ok(Handover::NoWindow));
    asked();

    let waiting = thread::spawn(move || hand_over_at(&name, None, None));
    let (_, nonce) = asked();
    let event = Event::open(&object::ready(nonce)).unwrap().unwrap();
    event.set().unwrap();
    assert_eq!(waiting.join().unwrap(), Ok(Handover::Done));
}

fn section(name: &str, size: u32, flags: u32) -> OwnedHandle {
    let name = Wide::new(name).unwrap();
    let protection =
        windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(PAGE_READWRITE.0 | flags);
    // SAFETY: the name ends with a 0.
    let section = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            protection,
            0,
            size,
            name.pcwstr(),
        )
    };
    // SAFETY: the call succeeded, so this is a new handle that only we have.
    unsafe { own(section.unwrap(), "a section") }.unwrap()
}

#[test]
fn an_entry_that_is_none_is_out_of_reach() {
    let unreachable = |name: &str| {
        assert!(matches!(find_at(name), Ok(Found::Unreachable)));
        assert!(claim_at(name, &version()).unwrap().is_none());
        assert_eq!(hand_over_at(name, None, None), Ok(Handover::NoWindow));
    };
    let threads = [
        // Nothing but zeros.
        (4096, 0),
        // Too small.
        (4, 0),
        // Without memory.
        (1 << 20, SEC_RESERVE.0),
    ]
    .map(|(size, flags)| {
        thread::spawn(move || {
            let name = name();
            let _section = section(&name, size, flags);
            unreachable(&name);
        })
    });
    for thread in threads {
        thread.join().unwrap();
    }
    // Another kind of object.
    let name = name();
    let _event = Event::create(&name).unwrap();
    unreachable(&name);
}

#[test]
fn the_entry_of_one_that_has_ended_does_not_stay_for_ever() {
    let this = "win::instance::tests::the_entry_of_one_that_has_ended_does_not_stay_for_ever";
    let name = format!(r"Local\Tasklumen.Test.{:032x}", 7);
    let Some(end) = testing::child(this) else {
        // Ends without giving anything back, as after a crash.
        std::mem::forget(claim_at(&name, &version()).unwrap());
        std::process::exit(7);
    };
    assert_eq!(end.code(), Some(7));
    assert!(matches!(find_at(&name), Ok(Found::Nobody)));

    // While somebody still looks at the entry, nobody can take the place.
    let name = self::name();
    let other = Other::new();
    let info = InstanceInfo {
        version: version(),
        process: other.process().id().unwrap(),
        suffix: random::nonce().unwrap(),
    };
    let user = Token::of_this_process().unwrap().facts().unwrap().user;
    let access = crate::win::sd::instance_section(&user);
    let section = Section::create(&name, &access, &info).unwrap().unwrap();
    assert_eq!(running(&name).info, info);
    drop(other);
    let start = Instant::now();
    assert!(matches!(find_at(&name), Ok(Found::Unreachable)));
    assert!(start.elapsed() >= LEFTOVER);
    let waiting = thread::spawn(move || find_at(&name));
    thread::sleep(SECOND / 2);
    drop(section);
    assert!(matches!(waiting.join().unwrap(), Ok(Found::Nobody)));
}

#[test]
fn it_is_asked_to_end_as_at_a_sign_out() {
    use std::cell::RefCell;

    thread_local! {
        static SEEN: RefCell<Vec<(u32, usize, isize)>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn handle(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if [WM_QUERYENDSESSION, WM_ENDSESSION].contains(&message) {
            SEEN.with_borrow_mut(|seen| seen.push((message, wparam.0, lparam.0)));
            if message == WM_ENDSESSION {
                // SAFETY: the window belongs to this thread.
                unsafe { DestroyWindow(window) }.unwrap();
                // SAFETY: the call has no conditions.
                unsafe { PostQuitMessage(0) };
            }
            return LRESULT(1);
        }
        // SAFETY: these are the values that Windows has passed.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    let (tell, told) = mpsc::channel();
    let program = thread::spawn(move || {
        let class = Wide::new(window_class::NOTIFY).unwrap();
        // SAFETY: without a name this is the program itself.
        let module = unsafe { GetModuleHandleW(None) }.unwrap();
        let kind = WNDCLASSW {
            lpfnWndProc: Some(handle),
            hInstance: module.into(),
            lpszClassName: class.pcwstr(),
            ..Default::default()
        };
        // SAFETY: the structure and the name in it outlive the call.
        assert_ne!(unsafe { RegisterClassW(&raw const kind) }, 0);
        // SAFETY: the class exists, and the window never becomes visible.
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
        .unwrap();
        tell.send(()).unwrap();
        let mut message = MSG::default();
        // SAFETY: the message outlives the calls.
        while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.as_bool() {
            // SAFETY: as above.
            unsafe { DispatchMessageW(&raw const message) };
        }
        SEEN.take()
    });
    told.recv().unwrap();

    let process = Process::current().unwrap();
    let info = InstanceInfo {
        version: version(),
        process: process.id().unwrap(),
        suffix: random::nonce().unwrap(),
    };
    let running = Running { info, process };
    // This process goes on, and nobody ends it by force.
    assert_eq!(running.close(SECOND * 2), Ok(false));
    let close = ENDSESSION_CLOSEAPP as isize;
    let expected = [(WM_QUERYENDSESSION, 0, close), (WM_ENDSESSION, 1, close)];
    assert_eq!(program.join().unwrap(), expected);
}

#[test]
fn the_age_of_a_process_is_known() {
    let this = Process::current().unwrap().id().unwrap();
    let first = age(this);
    assert!(first < SECOND * 3600, "{first:?}");
    thread::sleep(SECOND / 10);
    assert!(age(this) >= first + SECOND / 20);
    let future = ProcId {
        start: u64::MAX,
        ..this
    };
    assert_eq!(age(future), Duration::ZERO);
}
