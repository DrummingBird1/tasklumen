use super::*;
use std::cell::Cell;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use tasklumen_ipc::bounded::{BStr, BVec};
use tasklumen_ipc::instance::{Input, Surface, Why};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::instance::{Instance, claim_at};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

/// For what goes wrong. What works has the whole time and must not need it.
const SHORT: Duration = Duration::from_millis(600);

const VALUE: Input = Input::Value;
const NOT_YET: Input = Input::Unavailable(Why::NotSampledYet);
const FAILED: Input = Input::Unavailable(Why::SourceFailed);

fn status(cpu: Input) -> AppStatus {
    AppStatus {
        version: BStr::new("1.5.0").unwrap(),
        processes: VALUE,
        cpu,
        memory: VALUE,
        surface: Surface::Visible,
        stretched: BVec::new(),
        failed: BVec::new(),
    }
}

/// Where the new version is tried out. The instance lives in the process of the test.
struct Stage {
    name: String,
    instance: Option<Instance>,
}

impl Stage {
    fn empty() -> Self {
        let name = format!(r"Local\Tasklumen.Test.{}", random::nonce().unwrap());
        let instance = None;
        Self { name, instance }
    }

    /// The instance answers with these values for the processor, and then always with the last.
    fn with(answers: &'static [Input]) -> Self {
        let mut stage = Self::empty();
        let version = AppVersion::new("1.5.0").unwrap();
        let mut instance = claim_at(&stage.name, &version).unwrap().unwrap();
        let count = AtomicUsize::new(0);
        instance
            .serve(move |_| {
                let number = count.fetch_add(1, Ordering::Relaxed);
                let cpu = answers.get(number).or(answers.last()).unwrap();
                Some(AppReply::Status(status(*cpu)))
            })
            .unwrap();
        stage.instance = Some(instance);
        stage
    }

    fn prove(
        &self,
        time: Duration,
        app: &App,
        sets_ready: bool,
    ) -> std::result::Result<(), NotProven> {
        self.prove_with(time, app, sets_ready, None)
    }

    fn prove_with(
        &self,
        time: Duration,
        app: &App,
        sets_ready: bool,
        old: Option<&AppStatus>,
    ) -> std::result::Result<(), NotProven> {
        let start = |words: &[&str]| {
            let [word, nonce] = words else {
                panic!("{words:?}");
            };
            assert_eq!(*word, "--ready");
            if sets_ready {
                let event = object::ready(nonce.parse().unwrap());
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(100));
                    Event::open(&event).unwrap().unwrap().set().unwrap();
                });
            }
            Ok(app.process())
        };
        let this = std::env::current_exe().unwrap();
        prove_at(&self.name, time, start, |path| path == this, old)
    }
}

/// The program that was started. It ends with this number, or never.
struct App(Child);

impl App {
    fn that_runs() -> Self {
        Self::new("set /p x=")
    }

    fn that_ends_with(code: u32) -> Self {
        Self::new(&format!("exit {code}"))
    }

    fn new(command: &str) -> Self {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", command]);
        let cmd = cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        Self(cmd.spawn().unwrap())
    }

    fn process(&self) -> Process {
        Process::open(self.0.id(), PROCESS_ACCESS_RIGHTS(0)).unwrap()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_version_that_works_is_accepted_at_once() {
    let begin = Instant::now();
    let stage = Stage::with(&[VALUE]);
    let app = App::that_runs();
    assert_eq!(stage.prove(TIME, &app, true), Ok(()));
    // The first look at the processor gives no value yet.
    let stage = Stage::with(&[NOT_YET, NOT_YET, VALUE]);
    assert_eq!(stage.prove(TIME, &app, true), Ok(()));
    assert!(begin.elapsed() < TIME / 2);
}

#[test]
fn a_version_without_a_window_is_refused() {
    let stage = Stage::with(&[VALUE]);
    let runs = App::that_runs();
    assert_eq!(stage.prove(SHORT, &runs, false), Err(NotProven::NoWindow));
    let begin = Instant::now();
    let ends = App::that_ends_with(7);
    assert_eq!(stage.prove(TIME, &ends, false), Err(NotProven::Ended(7)));
    assert!(begin.elapsed() < TIME / 2);

    let missing = WinError::new("a", ERROR_FILE_NOT_FOUND);
    let start = |_: &[&str]| Err(missing);
    let result = prove_at(&stage.name, TIME, start, |_| true, None);
    assert_eq!(result, Err(NotProven::NotStarted(missing)));
}

#[test]
fn a_version_must_read_what_the_old_one_could() {
    let app = App::that_runs();
    let stage = Stage::with(&[FAILED]);
    let prove = |old: Option<Input>| {
        let old = old.map(status);
        stage.prove_with(SHORT, &app, true, old.as_ref())
    };
    assert_eq!(prove(None), Err(NotProven::NoData));
    assert_eq!(prove(Some(VALUE)), Err(NotProven::NoData));
    assert_eq!(prove(Some(FAILED)), Ok(()));
}

/// The user has pressed the shortcut in the same second.
#[test]
fn another_start_of_the_same_version_counts_too() {
    let stage = Stage::with(&[VALUE]);
    let app = App::that_ends_with(0);
    assert_eq!(stage.prove(TIME, &app, true), Ok(()));
    assert_eq!(stage.prove(SHORT, &app, false), Err(NotProven::NoWindow));
}

#[test]
fn another_copy_proves_nothing() {
    let stage = Stage::with(&[VALUE]);
    let app = App::that_runs();
    let start = |words: &[&str]| {
        let event = object::ready(words[1].parse().unwrap());
        Event::open(&event)?.unwrap().set()?;
        Ok(app.process())
    };
    let asked = Cell::new(0);
    let is_new = |path: &Path| {
        asked.set(asked.get() + 1);
        assert!(path.is_absolute());
        false
    };
    let result = prove_at(&stage.name, TIME, start, is_new, None);
    assert_eq!(result, Err(NotProven::OtherCopy));
    assert_eq!(asked.get(), 1);
}

#[test]
fn a_version_that_ends_after_its_first_frame_is_refused() {
    let nobody = Stage::empty();
    let runs = App::that_runs();
    assert_eq!(nobody.prove(SHORT, &runs, true), Err(NotProven::NoData));

    let begin = Instant::now();
    let ends = App::new("ping -n 2 127.0.0.1 >nul & exit 9");
    assert_eq!(nobody.prove(TIME, &ends, true), Err(NotProven::Ended(9)));
    assert!(begin.elapsed() < TIME / 2);
}

#[test]
fn a_version_that_does_not_work_is_ended() {
    let stage = Stage::with(&[VALUE]);
    let app = App::that_runs();
    let id = app.process().id().unwrap();
    let earlier = ProcId {
        start: id.start - 1,
        ..id
    };
    // The number belongs to another program now.
    end_at(&stage.name, earlier, |_| true).unwrap();
    assert!(app.process().is_running().unwrap());
    // The instance is this process, so it goes on.
    end_at(&stage.name, id, |_| true).unwrap();
    assert!(!app.process().is_running().unwrap());
    end_at(&stage.name, id, |_| true).unwrap();
}

#[test]
fn a_deadline_comes_nearer() {
    let until = Deadline::after(Duration::from_secs(60));
    thread::sleep(Duration::from_millis(50));
    let rest = until.rest();
    assert!(rest < Duration::from_secs(60) && rest > Duration::from_secs(30));
    assert_eq!(Deadline::after(Duration::ZERO).rest(), Duration::ZERO);
}
