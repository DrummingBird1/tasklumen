//! What is true at this moment. Whatever cannot be found out becomes the value that leads to
//! Windows Task Manager.

use super::World;
use crate::decide::{self, Ctx, UserKind};
use crate::entry::Entry;
use std::ffi::OsString;
use std::path::PathBuf;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::error::{Context, Result, WinError};
use tasklumen_ipc::win::registry::Hive;
use tasklumen_ipc::win::replacement;
use tasklumen_ipc::win::shell::{self, Shell};
use tasklumen_ipc::win::sid::Sid;
use tasklumen_ipc::win::token::{Token, TokenFacts};
use tasklumen_ipc::win::wide::from_units;
use windows::Win32::Foundation::{ERROR_NOT_FOUND, HANDLE};
use windows::Win32::Security::TOKEN_ACCESS_MASK;
use windows::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
};
use windows::Win32::System::Threading::GetCurrentThreadId;

pub(super) struct Facts {
    pub(super) ctx: Ctx,
    /// The app of the current version, if [`Ctx::app`] is true.
    pub(super) app: Option<PathBuf>,
    /// Only with administrator rights. Without them nobody has to look for it.
    pub(super) shell: Shell,
}

impl Facts {
    pub(super) fn of(world: &World, entry: Entry) -> Self {
        let nobody = WinError::new("look for the shell of the user", ERROR_NOT_FOUND);
        let mut facts = Self {
            ctx: Ctx {
                entry,
                bypass_marker: true,
                safe_mode: true,
                policy_disabled: true,
                user: UserKind::Service,
                default_desktop: false,
                app: false,
                elevated: true,
                shell: decide::Shell::Missing,
            },
            app: None,
            shell: Shell::Missing(nobody),
        };
        // Nothing that goes wrong here may keep Windows Task Manager from being opened.
        if matches!(entry, Entry::Inbox | Entry::SelfCheck) {
            return facts;
        }
        let Ok(token) = Token::of_this_process().and_then(|token| token.facts()) else {
            return facts;
        };
        let caller = world.caller.as_ref();
        let elevated = caller.map_or(token.elevated, |caller| caller.elevated);
        if elevated {
            facts.shell = shell::find();
        }
        let settings = match caller {
            Some(caller) => Ok(caller.settings.clone()),
            None => settings_of_the_user(&token, &facts.shell),
        };
        facts.app = app(world).ok().flatten();
        let inbox = world.inbox.as_ref();
        facts.ctx = Ctx {
            entry,
            // If we could not open it ourselves, Tasklumen is the only one that can open.
            bypass_marker: inbox.is_ok_and(|inbox| inbox.is_being_opened()),
            safe_mode: replacement::safe_mode(),
            policy_disabled: settings
                .and_then(|settings| replacement::is_forbidden(&settings))
                .unwrap_or(true),
            user: caller.map_or_else(|| kind_of(&token), |_| UserKind::Normal),
            default_desktop: caller.is_some() || is_default_desktop(),
            app: facts.app.is_some(),
            elevated,
            shell: match facts.shell {
                Shell::Medium(_) => decide::Shell::Medium,
                Shell::AlsoElevated => decide::Shell::AlsoElevated,
                Shell::Missing(_) => decide::Shell::Missing,
            },
        };
        facts
    }
}

/// Whether a message on the screen would reach somebody. The sign-in screen belongs to nobody, and
/// a window of Windows itself must not appear there.
pub(super) fn somebody_is_there() -> bool {
    let token = Token::of_this_process().and_then(|token| token.facts());
    token.is_ok_and(|token| kind_of(&token) == UserKind::Normal) && is_default_desktop()
}

fn app(world: &World) -> Result<Option<PathBuf>> {
    let install = world.install.as_ref().map_err(|error| *error)?;
    let version = install.in_use(&world.machine)?;
    Ok(version.map(|version| install.version_folder(&version).join(file::APP)))
}

/// If we have our rights from another account, the settings of that one do not count.
fn settings_of_the_user(token: &TokenFacts, shell: &Shell) -> Result<Hive> {
    Ok(Hive::user(&match shell {
        Shell::Medium(shell) => shell.token(TOKEN_ACCESS_MASK(0))?.facts()?.user,
        Shell::AlsoElevated | Shell::Missing(_) => token.user,
    }))
}

fn kind_of(token: &TokenFacts) -> UserKind {
    /// The accounts of people: those of this PC or of a domain, and those of Entra.
    const PEOPLE: [&str; 2] = ["S-1-5-21-", "S-1-12-1-"];
    /// The Windows session of the services. Nobody sees it.
    const SERVICES: u32 = 0;
    let user = token.user.to_string();
    if token.user == Sid::SYSTEM {
        UserKind::System
    } else if token.session != SERVICES && PEOPLE.iter().any(|people| user.starts_with(people)) {
        UserKind::Normal
    } else {
        UserKind::Service
    }
}

/// Whether a window that we open would be where the windows of the user are.
fn is_default_desktop() -> bool {
    let names = || {
        let what = "find the desktop";
        // SAFETY: the call has no conditions. The handle belongs to the process and is not closed.
        let station = unsafe { GetProcessWindowStation() }.context(what)?;
        // SAFETY: the calls have no conditions. The handle belongs to the thread and is not
        // closed.
        let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) }.context(what)?;
        Ok::<_, WinError>((name_of(HANDLE(station.0))?, name_of(HANDLE(desktop.0))?))
    };
    names().is_ok_and(|(station, desktop)| {
        station.eq_ignore_ascii_case("WinSta0") && desktop.eq_ignore_ascii_case("Default")
    })
}

/// The name of a window station or of a desktop.
fn name_of(object: HANDLE) -> Result<OsString> {
    let mut name = [0_u16; 64];
    // SAFETY: Windows may write as many bytes as `name` has, and it outlives the call.
    unsafe {
        GetUserObjectInformationW(
            object,
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            None,
        )
    }
    .context("read the name of the desktop")?;
    Ok(from_units(&name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::StationsAndDesktops::{
        CreateDesktopW, DESKTOP_CONTROL_FLAGS, SetThreadDesktop,
    };
    use windows::core::w;

    #[test]
    fn only_people_are_normal_users() {
        let token = Token::of_this_process().unwrap().facts().unwrap();
        let with = |user, session| {
            kind_of(&TokenFacts {
                user,
                session,
                ..token
            })
        };
        assert_eq!(with(Sid::SYSTEM, 1), UserKind::System);
        assert_eq!(with(Sid::ANONYMOUS, 1), UserKind::Service);
        assert_eq!(with(Sid::TRUSTED_INSTALLER, 1), UserKind::Service);
        // Whoever runs the tests is somebody, but not in the session of the services.
        assert_eq!(with(token.user, 1), UserKind::Normal);
        assert_eq!(with(token.user, 0), UserKind::Service);
    }

    #[test]
    fn another_desktop_is_not_that_of_the_user() {
        let on_another = std::thread::spawn(|| {
            const ALL: u32 = 0x1000_0000;
            let flags = DESKTOP_CONTROL_FLAGS(0);
            // SAFETY: the name ends with a 0. The desktop goes with this process.
            let desktop =
                unsafe { CreateDesktopW(w!("Tasklumen.Test"), None, None, flags, ALL, None) };
            // SAFETY: the desktop is open, and this thread has no windows.
            unsafe { SetThreadDesktop(desktop.unwrap()) }.unwrap();
            is_default_desktop()
        });
        assert!(!on_another.join().unwrap());
    }
}
