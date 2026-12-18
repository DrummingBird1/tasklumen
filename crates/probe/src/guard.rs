//! The last check before something is done to a process.
//!
//! The answer is a handle and not "yes", because a moment later the number can belong to another
//! process. What cannot be found out is a reason to refuse.

use crate::{
    core_windows,
    win::{Handle, Process, services::Services, system_folder},
};
use std::os::windows::io::{BorrowedHandle, OwnedHandle};
use tasklumen_core::model::{ProcId, Refusal, SecurityList};
use windows::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, HANDLE},
    System::Threading::{
        PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
        PROCESS_SUSPEND_RESUME, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    },
};

/// What is going to be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rights {
    Terminate,
    SuspendResume,
    /// Priority and efficiency mode.
    SetInformation,
}

/// The processes of Tasklumen. They are never the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnIds(Vec<u32>);

impl OwnIds {
    /// Only the calling process.
    pub fn current() -> Self {
        Self(vec![std::process::id()])
    }

    /// The service adds the app that it works for.
    pub fn with(mut self, pid: u32) -> Self {
        self.0.push(pid);
        self
    }

    pub fn contains(&self, pid: u32) -> bool {
        self.0.contains(&pid)
    }
}

/// A process to which it may be done. As long as this value lives, no other process gets its number.
#[derive(Debug)]
pub struct Pinned {
    /// With this one it was checked.
    look: Process,
    /// With the rights that were asked for.
    hand: Process,
}

impl Pinned {
    /// Valid only as long as `self` lives.
    pub fn raw(&self) -> HANDLE {
        self.hand.raw()
    }

    /// Asks again what can have changed since [`pin`]. For somebody who waited for the user.
    pub fn check_again(&self) -> Result<(), Refusal> {
        alone(&self.look)
    }

    /// The handle with the rights for the change, for somebody who keeps handles in the types of the
    /// standard library. [`check_handle`] asks again on it.
    pub fn into_handle(self) -> OwnedHandle {
        self.hand.into_handle().into_owned()
    }
}

/// [`Pinned::check_again`], for a handle that [`Pinned::into_handle`] has given away. It also makes
/// sure that it is still the process `id`.
pub fn check_handle(process: BorrowedHandle<'_>, id: ProcId) -> Result<(), Refusal> {
    let copy = process
        .try_clone_to_owned()
        .map_err(|_| Refusal::CheckFailed)?;
    let process = Process::from_handle(Handle::from(copy));
    match process.start() {
        Ok(start) if start == id.start => alone(&process),
        Ok(_) => Err(Refusal::IdentityChanged),
        Err(_) => Err(Refusal::CheckFailed),
    }
}

/// Checks the process and holds it.
///
/// The first handle asks only for what Windows gives for nearly every process, so every refusal has
/// its true reason. The rights to do something come last.
pub fn pin(
    id: ProcId,
    act: Rights,
    me: &OwnIds,
    security: &SecurityList,
) -> Result<Pinned, Refusal> {
    // The idle process and the kernel.
    if matches!(id.pid, 0 | 4) {
        return Err(Refusal::CoreWindows);
    }
    if me.contains(id.pid) {
        return Err(Refusal::SelfTarget);
    }
    let look = open(id, PROCESS_SYNCHRONIZE)?;
    alone(&look)?;
    let program = look.program().map_err(|_| Refusal::CheckFailed)?;
    if core_windows::is_core(&program, system_folder()) {
        return Err(Refusal::CoreWindows);
    }
    let services = Services::open().and_then(|services| services.all());
    let services = services.map_err(|_| Refusal::CheckFailed)?;
    let mut inside = services.iter().filter(|service| service.pid == id.pid);
    let has_security = inside
        .clone()
        .any(|service| security.covers_service(&service.name));
    if has_security || security.covers_program(&program) {
        return Err(Refusal::SecuritySoftware);
    }
    // For speed and priority, it does not matter. Otherwise they would end without a warning.
    if act != Rights::SetInformation && inside.next().is_some() {
        return Err(Refusal::HostsServices);
    }
    let hand = open(id, PROCESS_SYNCHRONIZE | act.of_windows())?;
    Ok(Pinned { look, hand })
}

/// Whether Windows itself wants it to be left alone.
fn alone(process: &Process) -> Result<(), Refusal> {
    if process.is_critical().map_err(|_| Refusal::CheckFailed)? {
        return Err(Refusal::Critical);
    }
    if process.is_protected().map_err(|_| Refusal::CheckFailed)? {
        return Err(Refusal::Protected);
    }
    Ok(())
}

fn open(id: ProcId, rights: PROCESS_ACCESS_RIGHTS) -> Result<Process, Refusal> {
    let rights = rights | PROCESS_QUERY_LIMITED_INFORMATION;
    let process = Process::open(id.pid, rights).map_err(|error| match error.code() {
        code if code == ERROR_INVALID_PARAMETER.to_hresult() => Refusal::Gone,
        code if code == ERROR_ACCESS_DENIED.to_hresult() => Refusal::NotAllowedByAcl,
        _ => Refusal::CheckFailed,
    })?;
    match process.start() {
        Ok(start) if start == id.start => Ok(process),
        Ok(_) => Err(Refusal::IdentityChanged),
        Err(_) => Err(Refusal::CheckFailed),
    }
}

impl Rights {
    const fn of_windows(self) -> PROCESS_ACCESS_RIGHTS {
        match self {
            Self::Terminate => PROCESS_TERMINATE,
            Self::SuspendResume => PROCESS_SUSPEND_RESUME,
            Self::SetInformation => PROCESS_SET_INFORMATION,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{nt::processes::running, win::own_process};
    use std::process::{Child, Command, Stdio};
    use tasklumen_core::model::Mono;

    /// A program that waits for its input, and ends with the test.
    struct Waits(Child);

    impl Waits {
        fn new() -> (Self, ProcId) {
            let program = format!(r"{}\more.com", system_folder());
            let child = Command::new(program)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let pid = child.id();
            let id = running(Mono(0))
                .unwrap()
                .into_iter()
                .find(|id| id.pid == pid);
            (Self(child), id.unwrap())
        }
    }

    impl Drop for Waits {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn nobody() -> OwnIds {
        OwnIds(Vec::new())
    }

    #[test]
    fn a_program_of_the_user_may_be_ended() {
        let (_waits, id) = Waits::new();
        let security = SecurityList::default();
        for act in [
            Rights::Terminate,
            Rights::SuspendResume,
            Rights::SetInformation,
        ] {
            let pinned = pin(id, act, &OwnIds::current(), &security).unwrap();
            assert!(!pinned.raw().is_invalid());
            assert_eq!(pinned.check_again(), Ok(()));
        }
        let refused = |id, me: &OwnIds, security: &SecurityList| {
            pin(id, Rights::Terminate, me, security).map(|_| ())
        };
        let other = ProcId {
            start: id.start + 1,
            ..id
        };
        assert_eq!(
            refused(other, &nobody(), &security),
            Err(Refusal::IdentityChanged)
        );
        assert_eq!(
            refused(id, &nobody().with(id.pid), &security),
            Err(Refusal::SelfTarget)
        );
        let guarded = SecurityList {
            folders: vec![system_folder().into()],
            ..SecurityList::default()
        };
        assert_eq!(
            refused(id, &nobody(), &guarded),
            Err(Refusal::SecuritySoftware)
        );
    }

    #[test]
    fn a_handle_that_was_given_away_is_checked_again() {
        use std::os::windows::io::AsHandle;
        let (_waits, id) = Waits::new();
        let pinned = pin(id, Rights::Terminate, &nobody(), &SecurityList::default()).unwrap();
        let handle = pinned.into_handle();
        assert_eq!(check_handle(handle.as_handle(), id), Ok(()));
        let other = ProcId {
            start: id.start + 1,
            ..id
        };
        assert_eq!(
            check_handle(handle.as_handle(), other),
            Err(Refusal::IdentityChanged)
        );
    }

    #[test]
    fn windows_and_tasklumen_are_left_alone() {
        let refused = |id| {
            pin(
                id,
                Rights::Terminate,
                &OwnIds::current(),
                &SecurityList::default(),
            )
            .err()
        };
        assert_eq!(refused(own_process().unwrap()), Some(Refusal::SelfTarget));
        assert_eq!(
            refused(ProcId { pid: 4, start: 0 }),
            Some(Refusal::CoreWindows)
        );
        // No process has such a number: they are all divided by 4.
        assert!(refused(ProcId { pid: 3, start: 0 }).is_some());
        let list = crate::nt::processes::ProcessList::default()
            .read(tasklumen_core::model::Mono(0))
            .unwrap();
        let named = |name: &str| {
            let is_it =
                |row: &&tasklumen_core::model::raw::RawProc| row.name.eq_ignore_ascii_case(name);
            list.rows.iter().filter(is_it).map(|row| row.id).next()
        };
        // An administrator gets another reason than others, but nobody gets a handle.
        for name in ["csrss.exe", "lsass.exe", "services.exe", "svchost.exe"] {
            let id = named(name).unwrap();
            assert!(refused(id).is_some(), "{name}");
        }
    }
}
