//! Measures the work of the launcher itself for a normal start: from the moment in which Windows
//! creates its process to the moment in which it creates the one of the app.
//!
//! ```text
//! cargo --config .cargo/privileged.toml build --profile release-privileged --bins --examples -p tasklumen-launcher
//! target\release-privileged\examples\own_time.exe | Out-Host
//! ```
//!
//! This program plays the launcher and the app, in a folder and with settings of its own. So
//! nothing opens, and the time of the app does not count. It creates these settings anew in every
//! round, which the launcher does not have to do. With the path of the launcher as its argument it
//! also measures how long a whole `--selfcheck` takes.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    win::run().unwrap();
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};
    use std::{env, fs, io, process};
    use tasklumen_ipc::ids::Nonce;
    use tasklumen_ipc::names::{arg, file, object, registry};
    use tasklumen_ipc::version::AppVersion;
    use tasklumen_ipc::win::event::Event;
    use tasklumen_ipc::win::harden;
    use tasklumen_ipc::win::install::Install;
    use tasklumen_ipc::win::process::Process;
    use tasklumen_ipc::win::registry::{Lasting, Registry, Value};
    use tasklumen_ipc::win::shell::inbox::Inbox;
    use tasklumen_ipc::win::testing::TestHive;
    use tasklumen_launcher::entry::Entry;
    use tasklumen_launcher::win::World;

    const ROUNDS: usize = 101;
    const VERSION: &str = "1.0.0";
    const LAUNCH: &str = "--launch";
    const CREATED: &str = "created.txt";

    pub(crate) fn run() -> io::Result<()> {
        let words: Vec<String> = env::args().skip(1).collect();
        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [LAUNCH, folder] => play_the_launcher(folder.into()),
            [arg::READY, nonce] => play_the_app(nonce.parse().unwrap()),
            [] => measure(),
            [launcher] => {
                measure()?;
                measure_the_check(launcher)
            }
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    /// When Windows has created this process, in its units of 100 ns.
    fn created() -> u64 {
        Process::current().unwrap().id().unwrap().start
    }

    fn play_the_app(nonce: Nonce) -> io::Result<()> {
        let created = created().to_string();
        fs::write(env::current_exe()?.with_file_name(CREATED), created)?;
        let ready = Event::open(&object::ready(nonce)).unwrap().unwrap();
        ready.set().unwrap();
        Ok(())
    }

    fn play_the_launcher(folder: PathBuf) -> io::Result<()> {
        harden::at_start().unwrap();
        let machine = TestHive::new();
        machine
            .create_key(registry::MACHINE, Lasting::Always)
            .unwrap();
        for (name, value) in [
            (registry::INSTALL_DIR, folder.to_str().unwrap()),
            (registry::CURRENT_VERSION, VERSION),
        ] {
            let value = Value::from_text(value);
            machine.write(registry::MACHINE, name, &value).unwrap();
        }
        // This opens nothing but a file that does not exist.
        let inbox = Inbox::for_test(&folder.join("none.exe"), r"Local\Tasklumen.OwnTime", true);
        let world = World {
            machine: machine.clone(),
            install: Ok(Install::at(folder)),
            inbox: Ok(inbox),
            instance: format!(r"Local\Tasklumen.OwnTime.{}", process::id()),
            tell: Box::new(|error| panic!("{error}")),
            ..World::of_this_pc()
        };
        let code = tasklumen_launcher::win::run(world, Entry::Ifeo);
        drop(machine);
        process::exit(code.cast_signed());
    }

    fn measure() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let install = Install::at(folder.path().join("Tasklumen"));
        let version = AppVersion::new(VERSION).unwrap();
        let app = install.version_folder(&version).join(file::APP);
        fs::create_dir_all(app.parent().unwrap())?;
        fs::copy(env::current_exe()?, &app)?;
        let round = || {
            let mut launcher = Command::new(env::current_exe()?);
            let launcher = launcher.arg(LAUNCH).arg(install.folder()).spawn()?;
            let launcher = Process::from_handle(launcher.into());
            launcher.wait(None).unwrap();
            assert_eq!(launcher.exit_code(), Ok(Some(0)));
            let app = fs::read_to_string(app.with_file_name(CREATED))?;
            let app: u64 = app.parse().unwrap();
            let time = app - launcher.id().unwrap().start;
            Ok(Duration::from_nanos(time * 100))
        };
        report("until the app is created", round)
    }

    fn measure_the_check(launcher: &str) -> io::Result<()> {
        let round = || {
            let begin = Instant::now();
            let end = Command::new(Path::new(launcher))
                .arg(arg::SELF_CHECK)
                .status()?;
            assert!(end.success());
            Ok(begin.elapsed())
        };
        report("a whole --selfcheck", round)
    }

    fn report(what: &str, round: impl Fn() -> io::Result<Duration>) -> io::Result<()> {
        let mut times = (0..ROUNDS)
            .map(|_| round())
            .collect::<io::Result<Vec<_>>>()?;
        times.sort();
        println!(
            "{what}: median {:.1?}, 9 of 10 below {:.1?}, shortest {:.1?}, {ROUNDS} rounds",
            times[ROUNDS / 2],
            times[ROUNDS * 9 / 10],
            times[0],
        );
        Ok(())
    }
}
