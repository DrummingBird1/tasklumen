//! The whole program: from the words on its command line to the number that it returns.

use crate::PAYLOAD;
use crate::apply;
use crate::args::{AS_ADMINISTRATOR, Arguments, Choice, Command, Scope};
use crate::install;
use crate::message::{Message, Task};
use crate::per_user::{self, PerUser};
use crate::problem::Problem;
use crate::register;
use crate::repair;
use crate::replace;
use crate::steps::Failed;
use crate::system::System;
use crate::texts::Texts;
use crate::ui::{Silent, Ui};
use crate::uninstall::{self, Removed};
use crate::upgrade;
use crate::win::desktop::SignedIn;
use crate::win::environment;
use crate::win::page::{Decision, decide};
use crate::win::pc::Pc;
use crate::win::window::{self, show_while, tell};
use std::env;
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tasklumen_ipc::names::{PRODUCT, arg, exit};
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::folders::local_app_data;
use tasklumen_ipc::win::harden;
use tasklumen_ipc::win::install::Install;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::shell::{self, Shell, Speed, start_as_user};
use tasklumen_ipc::win::token::Token;
use tasklumen_update::order::Order;
use tasklumen_update::package::Payload;
use tasklumen_update::win::open;

type Outcome<T = ()> = std::result::Result<T, Problem>;

/// What this program returns, and what the user reads before that.
type End = (u32, Option<Message>);

const DONE: End = (exit::OK, None);

/// The whole program.
pub fn run() -> ExitCode {
    let code = Setup::begin().unwrap_or_else(|error| {
        say(&error);
        exit::FAILED_AND_UNDONE
    });
    // Another start of setup that Windows has ended returns a number that does not fit.
    u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from)
}

struct Setup {
    texts: &'static Texts,
    own: AppVersion,
    /// This program, to start it again.
    program: PathBuf,
    words: Vec<OsString>,
    is_elevated: bool,
    is_silent: bool,
    has_asked: bool,
}

impl Setup {
    fn begin() -> Outcome<u32> {
        harden::abort_on_panic();
        harden::at_start()?;
        let is_elevated = Token::of_this_process()?.facts()?.elevated;
        if is_elevated {
            // With the rights of the user this would protect nobody, because any of his programs
            // can do what this one can. And the folders for his data may be behind a link.
            harden::forbid_foreign_code()?;
        }
        let words: Vec<_> = env::args_os().skip(1).collect();
        let texts = window::texts();
        let arguments = match Arguments::parse(words.iter().cloned()) {
            Ok(arguments) => arguments,
            Err(misuse) => {
                say(&misuse);
                if !words.iter().any(|word| word == arg::SILENT) {
                    let _ = tell(texts, &Message::misuse(texts, misuse.to_string()));
                }
                return Ok(exit::FAILED_AND_UNDONE);
            }
        };
        let command = arguments.command;
        // Other programs wait for these two, and nobody looks at a window.
        let is_internal = matches!(command, Command::SelfCheck | Command::Register);
        let setup = Self {
            texts,
            own: AppVersion::this().map_err(|_| Problem::BadPayload)?,
            program: Process::current()?.image()?,
            words,
            is_elevated,
            is_silent: arguments.is_silent || is_internal,
            has_asked: arguments.has_asked,
        };
        Ok(setup.work(&command).unwrap_or_else(|problem| {
            let (code, message) = setup.failed(task_of(&command), &problem.into());
            setup.tell(message.as_ref());
            code
        }))
    }

    fn work(&self, command: &Command) -> Outcome<u32> {
        match command {
            Command::SelfCheck => {
                PAYLOAD.map(parse).transpose()?;
                Ok(exit::OK)
            }
            Command::Register => self.register(),
            Command::Install(choice) => self.install(*choice),
            Command::Apply {
                package,
                allow_downgrade,
            } => self.change(Task::Update, |pc| self.apply(pc, package, *allow_downgrade)),
            Command::Repair => self.change(Task::Mend, |pc| self.repair(pc)),
            Command::Uninstall => self.change(Task::Remove, |pc| {
                let removed = uninstall::run(pc)?;
                let message = Message::removed(self.texts, removed, pc.opens().as_ref());
                Ok((exit::OK, Some(message)))
            }),
            Command::ReplaceOn(instead_of) => self.change(Task::ReplaceOn, |pc| {
                replace::on(pc.lock(), *instead_of).map_err(Problem::ReplacementRefused)?;
                Ok(DONE)
            }),
            Command::ReplaceOff => self.change(Task::ReplaceOff, |pc| {
                let now = replace::off(pc.lock())?;
                Ok((exit::OK, Message::given_back(self.texts, &now)))
            }),
        }
    }

    /// Changes the installed copy. Without the rights for it another start of this program does
    /// that.
    fn change(
        &self,
        task: Task,
        work: impl FnOnce(&Pc) -> std::result::Result<End, Failed>,
    ) -> Outcome<u32> {
        if !self.is_elevated {
            if self.is_silent || self.has_asked {
                return Err(Problem::NoAdministrator);
            }
            return self.ask_for_administrator();
        }
        environment::forget_the_user()?;
        Ok(self.show(task, |ui| {
            let pc = Pc::take(&self.own, ui)?;
            let end = work(&pc);
            pc.leave();
            end
        }))
    }

    fn ask_for_administrator(&self) -> Outcome<u32> {
        let words: Option<Vec<_>> = self.words.iter().map(|word| word.to_str()).collect();
        // Only the path of a package can have letters that do not exist, and ours never do.
        let mut words = words.ok_or(Problem::NotLocal)?;
        words.push(AS_ADMINISTRATOR);
        match Process::start_as_administrator(&self.program, &words, None)? {
            Some(started) => Ok(result_of(&started)?),
            // He said no, and Windows has already shown him that.
            None => Ok(exit::FAILED_AND_UNDONE),
        }
    }

    /// Does the work and shows what comes of it. In silent mode without a window.
    fn show(
        &self,
        task: Task,
        work: impl FnOnce(&dyn Ui) -> std::result::Result<End, Failed>,
    ) -> u32 {
        let work = |ui: &dyn Ui| work(ui).unwrap_or_else(|failed| self.failed(task, &failed));
        if self.is_silent {
            work(&Silent).0
        } else {
            show_while(self.texts, task, work)
        }
    }

    fn failed(&self, task: Task, failed: &Failed) -> End {
        say(failed);
        let message = Message::failed(self.texts, task, failed);
        (failed.problem().exit_code(), Some(message))
    }

    fn tell(&self, message: Option<&Message>) {
        if let Some(message) = message
            && !self.is_silent
        {
            // Without a window there is still the number that this program returns.
            let _ = tell(self.texts, message);
        }
    }

    /// A part of the work of another setup, which waits for this one.
    fn register(&self) -> Outcome<u32> {
        if !self.is_elevated {
            return Err(Problem::NoAdministrator);
        }
        environment::forget_the_user()?;
        let pc = Pc::of_the_setup_that_waits(&self.own, &Silent)?;
        register::run(&pc, &self.own, Order::THIS_BUILD)?;
        Ok(exit::OK)
    }

    /// What the download does.
    fn install(&self, choice: Choice) -> Outcome<u32> {
        let payload = parse(PAYLOAD.ok_or(Problem::NoPayload)?)?;
        let installed = Install::of_this_pc()?.in_use(&Hive::machine())?;
        let choice = if choice.scope.is_some() {
            choice
        } else {
            let installed = installed.as_ref();
            match decide(
                self.texts,
                &self.own,
                installed,
                &self.program,
                self.is_elevated,
            )? {
                Decision::Nothing => return Ok(exit::FAILED_AND_UNDONE),
                Decision::Here(choice) => choice,
                Decision::Elsewhere(started) => return Ok(result_of(&started)?),
            }
        };
        if choice.scope == Some(Scope::User) {
            return self.install_for_user(&payload, choice, installed.is_some());
        }
        self.change(self.task_after(installed.as_ref()), |pc| {
            let (files, order) = (payload.files(), Order::THIS_BUILD);
            let done = install::run(pc, &self.own, files, order, choice.update_check)?;
            let message = match done {
                install::Done::Installed => self.installed(install::start(pc, &self.own)),
                install::Done::Changed => None,
                install::Done::Mended => Some(Message::in_order(self.texts, &self.own)),
            };
            Ok((exit::OK, message))
        })
    }

    fn install_for_user(
        &self,
        payload: &Payload,
        choice: Choice,
        is_installed: bool,
    ) -> Outcome<u32> {
        if self.is_elevated {
            let shell = shell::find();
            match shell {
                // The copy belongs to the user who is signed in here, and our rights may come from
                // another account.
                Shell::Medium(_) => {
                    let mut words = choice.words();
                    words.extend(self.is_silent.then_some(arg::SILENT));
                    let started = start_as_user(&shell, &self.program, &words, Speed::Normal)?;
                    return Ok(result_of(&started)?);
                }
                Shell::AlsoElevated => {}
                Shell::Missing(_) => return Err(Problem::ElevatedPerUser),
            }
        }
        if is_installed {
            self.tell(Some(&Message::for_all_already(self.texts)));
            return Ok(exit::OK);
        }
        let folder = local_app_data()?.join("Programs").join(PRODUCT);
        let user = Hive::current_user();
        let task = self.task_after(per_user::installed(&folder, &user)?.as_ref());
        Ok(self.show(task, |ui| {
            let copy = PerUser {
                folder,
                user: &user,
                desktop: &SignedIn,
                ui,
            };
            let done = copy.run(&self.own, payload.files(), choice.update_check)?;
            let message = match done {
                per_user::Done::Installed => self.installed(copy.start()),
                per_user::Done::Changed => None,
                per_user::Done::Same => Some(Message::installed(self.texts, &self.own, false)),
            };
            Ok((exit::OK, message))
        }))
    }

    /// `None`: the window of the new app is open and says enough.
    fn installed(&self, runs: Outcome<bool>) -> Option<Message> {
        let another_runs = match runs {
            Ok(true) => return None,
            Ok(false) => true,
            // The user can open it himself.
            Err(problem) => {
                say(&problem);
                false
            }
        };
        Some(Message::installed(self.texts, &self.own, another_runs))
    }

    /// What this version does after the one that is there.
    fn task_after(&self, installed: Option<&AppVersion>) -> Task {
        match installed {
            None => Task::Install,
            Some(installed) if *installed == self.own => Task::Mend,
            Some(_) => Task::Update,
        }
    }

    fn apply(
        &self,
        pc: &Pc,
        package: &Path,
        allow_downgrade: bool,
    ) -> std::result::Result<End, Failed> {
        let package = open(package).map_err(Problem::from)?;
        let Some(update) = apply::judge(pc, &self.own, &package, allow_downgrade)? else {
            return Ok(DONE);
        };
        match update.run(pc) {
            // The old app is there again and says why.
            Err(failed @ Failed::Undone(_)) if apply::app_is_back(pc) => {
                let (code, _) = self.failed(Task::Update, &failed);
                Ok((code, None))
            }
            result => result.map(|()| DONE),
        }
    }

    fn repair(&self, pc: &Pc) -> std::result::Result<End, Failed> {
        repair::run(pc)?;
        let message = match upgrade::installed(pc.machine())? {
            Some(version) => Message::in_order(self.texts, &version),
            // There was only the rest of a setup that was stopped.
            None => {
                let removed = Removed {
                    data_stays: false,
                    later: false,
                };
                Message::removed(self.texts, removed, None)
            }
        };
        Ok((exit::OK, Some(message)))
    }
}

/// For a message before the work begins.
fn task_of(command: &Command) -> Task {
    match command {
        Command::SelfCheck | Command::Install(_) => Task::Install,
        Command::Apply { .. } | Command::Register => Task::Update,
        Command::Repair => Task::Mend,
        Command::Uninstall => Task::Remove,
        Command::ReplaceOn(_) => Task::ReplaceOn,
        Command::ReplaceOff => Task::ReplaceOff,
    }
}

fn parse(payload: &[u8]) -> Outcome<Payload<'_>> {
    Payload::parse(payload).map_err(|_| Problem::BadPayload)
}

/// Waits for another start of this program.
fn result_of(started: &Process) -> Result<u32> {
    started.wait(None)?;
    Ok(started.exit_code()?.unwrap_or(exit::FAILED_AND_UNDONE))
}

/// One line for scripts, and for the setup that waits for this one.
fn say(text: &dyn fmt::Display) {
    // Often nobody is there to read it. That is no reason to stop in the middle of the work.
    let _ = writeln!(io::stderr(), "{text}");
}
