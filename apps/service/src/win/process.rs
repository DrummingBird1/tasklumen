//! What is done to a process, always on the handle that the guard has opened.

use super::failure;
use crate::os::{Change, Failure};
use crate::probe::{Probe, Rights};
use std::time::{Duration, Instant};
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::msg::{Priority, Refusal};
use tasklumen_ipc::win::error::{Context, Result as WinResult};
use tasklumen_ipc::win::handle::raw;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::sid::Sid;
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::Security::TOKEN_ACCESS_MASK;
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetProcessAffinityMask,
    GetProcessGroupAffinity, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetPriorityClass, SetProcessAffinityMask, SetProcessInformation,
};

/// What a process returns that the user has ended. Windows Task Manager does the same.
const ENDED_BY_USER: u32 = 1;

/// A process that the guard has let pass. The handle can do what the change needs, and no more.
#[derive(Debug)]
pub(crate) struct Pinned {
    process: Process,
    id: ProcId,
}

pub(super) fn pin(
    probe: &impl Probe,
    id: ProcId,
    change: Change,
    own: &[u32],
) -> Result<Pinned, Failure> {
    let rights = match change {
        Change::End => Rights::Terminate,
        Change::Suspend | Change::Resume if !probe.can_suspend() => {
            return Err(Failure::Unsupported);
        }
        Change::Suspend | Change::Resume => Rights::SuspendResume,
        Change::Priority(_) | Change::Affinity { .. } | Change::Efficiency(_) => {
            Rights::SetInformation
        }
    };
    let process = probe.pin(id, rights, own).map_err(Failure::Refused)?;
    // Windows ignores the last two bits of a number. So a wrong one could lead to the process of
    // another number, and what was found out about the number would not be true for the process.
    if process.id().map_err(failure)? != id {
        return Err(Failure::Refused(Refusal::IdentityChanged));
    }
    if let Change::Affinity { group, mask } = change {
        check_affinity(&process, group, mask)?;
    }
    Ok(Pinned { process, id })
}

pub(super) fn check_again(probe: &impl Probe, pinned: &Pinned) -> Result<(), Failure> {
    if !pinned.process.is_running().map_err(failure)? {
        return Err(Failure::Refused(Refusal::Gone));
    }
    let result = probe.check_again(&pinned.process, pinned.id);
    result.map_err(Failure::Refused)
}

/// `None` also if Windows does not allow the administrator to know it.
pub(super) fn user_of(pinned: &Pinned) -> Option<Sid> {
    let token = pinned.process.token(TOKEN_ACCESS_MASK(0)).ok()?;
    Some(token.facts().ok()?.user)
}

pub(super) fn change(probe: &impl Probe, pinned: &Pinned, change: Change) -> Result<(), Failure> {
    let process = &pinned.process;
    match change {
        Change::End => match process.terminate(ENDED_BY_USER) {
            // The handle has the right. Windows says this about a process that is ending already.
            Err(error) if error.is(ERROR_ACCESS_DENIED) => Ok(()),
            result => result.map_err(failure),
        },
        Change::Suspend => probe.suspend(process),
        Change::Resume => probe.resume(process),
        Change::Priority(class) => set_class(process, class_of(class)).map_err(failure),
        Change::Affinity { group, mask } => {
            let mask = check_affinity(process, group, mask)?;
            // SAFETY: the process is open during the call.
            unsafe { SetProcessAffinityMask(raw(process), mask) }
                .context("set the processors of a process")
                .map_err(failure)
        }
        Change::Efficiency(on) => set_efficiency(process, on).map_err(failure),
    }
}

/// The time is for all of them together.
pub(super) fn wait_for_end(processes: &[&Pinned], time: Duration) -> Vec<bool> {
    let began = Instant::now();
    let has_ended = |pinned: &&Pinned| {
        let left = time.saturating_sub(began.elapsed());
        pinned.process.wait(Some(left)).unwrap_or(false)
    };
    processes.iter().map(has_ended).collect()
}

fn class_of(priority: Priority) -> PROCESS_CREATION_FLAGS {
    match priority {
        Priority::Idle => IDLE_PRIORITY_CLASS,
        Priority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        Priority::Normal => NORMAL_PRIORITY_CLASS,
        Priority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        Priority::High => HIGH_PRIORITY_CLASS,
    }
}

fn set_class(process: &Process, class: PROCESS_CREATION_FLAGS) -> WinResult<()> {
    // SAFETY: the process is open during the call.
    unsafe { SetPriorityClass(raw(process), class) }.context("set the priority of a process")
}

/// The mask, if it can be set: the process runs in this group of processors and in no other one,
/// and the mask names only processors of this group. A PC has more than one group only if it has
/// more than 64 processors.
fn check_affinity(process: &Process, group: u16, mask: u64) -> Result<usize, Failure> {
    let (mut count, mut groups) = (1, [0_u16]);
    // SAFETY: the process is open during the call. There is room for one group, as `count` says,
    // and both outlive the call. With more groups it fails.
    let has_one = unsafe {
        GetProcessGroupAffinity(raw(process), &raw mut count, groups.as_mut_ptr()).as_bool()
    };
    if !has_one || count != 1 || groups != [group] {
        return Err(Failure::Unsupported);
    }
    let (mut now, mut all) = (0, 0);
    // SAFETY: the process is open during the call, and both numbers outlive it.
    unsafe { GetProcessAffinityMask(raw(process), &raw mut now, &raw mut all) }
        .context("read the processors of a process")
        .map_err(failure)?;
    match usize::try_from(mask) {
        Ok(mask) if mask != 0 && mask & !all == 0 => Ok(mask),
        _ => Err(Failure::Unsupported),
    }
}

/// On: it runs slowly and only when nobody else wants to. Off: Windows decides again.
fn set_efficiency(process: &Process, on: bool) -> WinResult<()> {
    set_throttling(process, on)?;
    let class = if on {
        IDLE_PRIORITY_CLASS
    } else {
        NORMAL_PRIORITY_CLASS
    };
    let result = set_class(process, class);
    if on && result.is_err() {
        // Not the half of it.
        let _ = set_throttling(process, false);
    }
    result
}

fn set_throttling(process: &Process, on: bool) -> WinResult<()> {
    let speed = if on {
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
    } else {
        0
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: speed,
        StateMask: speed,
    };
    // SAFETY: the process is open, and this kind of information is this structure, which outlives
    // the call.
    unsafe {
        SetProcessInformation(
            raw(process),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    }
    .context("set the efficiency mode of a process")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tests::{Child, NoGuard};
    use windows::Win32::System::Threading::{
        GetPriorityClass, GetProcessInformation, PROCESS_ACCESS_RIGHTS,
    };

    const GONE: Failure = Failure::Refused(Refusal::Gone);

    fn pinned(child: &Child, change: Change) -> Pinned {
        pin(&NoGuard::default(), child.id(), change, &[]).unwrap()
    }

    fn class(pinned: &Pinned) -> PROCESS_CREATION_FLAGS {
        // SAFETY: the process is open during the call.
        PROCESS_CREATION_FLAGS(unsafe { GetPriorityClass(raw(&pinned.process)) })
    }

    /// What somebody has decided about the speed, and how.
    fn throttling(pinned: &Pinned) -> (u32, u32) {
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        // SAFETY: the process is open, and this kind of information is this structure, which
        // outlives the call.
        unsafe {
            GetProcessInformation(
                raw(&pinned.process),
                ProcessPowerThrottling,
                (&raw mut state).cast(),
                size_of_val(&state) as u32,
            )
        }
        .unwrap();
        (state.ControlMask, state.StateMask)
    }

    #[test]
    fn a_process_ends_once() {
        let [child, other] = [Child::start(), Child::start()];
        let [victim, other] = [&child, &other].map(|child| pinned(child, Change::End));
        assert_eq!(check_again(&NoGuard::default(), &victim), Ok(()));
        assert!(user_of(&victim).is_some());
        let none = Duration::ZERO;
        assert_eq!(wait_for_end(&[&victim, &other], none), [false, false]);

        assert_eq!(change(&NoGuard::default(), &victim, Change::End), Ok(()));
        let time = Duration::from_millis(300);
        let began = Instant::now();
        // The one that does not end uses up the time, and the other one is seen all the same.
        assert_eq!(wait_for_end(&[&other, &victim], time), [false, true]);
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(victim.process.exit_code().unwrap(), Some(ENDED_BY_USER));

        assert_eq!(check_again(&NoGuard::default(), &victim), Err(GONE));
        // Somebody else was faster, between the check and the change.
        assert_eq!(change(&NoGuard::default(), &victim, Change::End), Ok(()));
    }

    #[test]
    fn a_number_that_only_looks_like_another_one_leads_nowhere() {
        let child = Child::start();
        let ProcId { pid, start } = child.id();
        // For Windows this is the same process.
        let wrong = ProcId {
            pid: pid + 1,
            start,
        };
        assert!(Process::open(wrong.pid, PROCESS_ACCESS_RIGHTS(0)).is_ok());
        let changed = Failure::Refused(Refusal::IdentityChanged);
        let result = pin(&NoGuard::default(), wrong, Change::End, &[]);
        assert_eq!(result.err(), Some(changed));
    }

    #[test]
    fn every_priority_arrives() {
        let child = Child::start();
        let target = pinned(&child, Change::Priority(Priority::Idle));
        for (priority, expected) in [
            (Priority::Idle, IDLE_PRIORITY_CLASS),
            (Priority::BelowNormal, BELOW_NORMAL_PRIORITY_CLASS),
            (Priority::AboveNormal, ABOVE_NORMAL_PRIORITY_CLASS),
            (Priority::High, HIGH_PRIORITY_CLASS),
            (Priority::Normal, NORMAL_PRIORITY_CLASS),
        ] {
            let order = Change::Priority(priority);
            assert_eq!(change(&NoGuard::default(), &target, order), Ok(()));
            assert_eq!(class(&target), expected);
        }
    }

    #[test]
    fn efficiency_mode_goes_on_and_off_again() {
        let child = Child::start();
        let target = pinned(&child, Change::Efficiency(true));
        assert_eq!(throttling(&target), (0, 0));
        for _ in 0..2 {
            assert_eq!(
                change(&NoGuard::default(), &target, Change::Efficiency(true)),
                Ok(())
            );
            assert_eq!(throttling(&target), (1, 1));
            assert_eq!(class(&target), IDLE_PRIORITY_CLASS);
            assert_eq!(
                change(&NoGuard::default(), &target, Change::Efficiency(false)),
                Ok(())
            );
            // Not "always fast", which is something else.
            assert_eq!(throttling(&target), (0, 0));
            assert_eq!(class(&target), NORMAL_PRIORITY_CLASS);
        }
    }

    #[test]
    fn only_processors_that_exist_can_be_chosen() {
        let child = Child::start();
        let affinity = |group, mask| Change::Affinity { group, mask };
        let target = pinned(&child, affinity(0, 1));
        assert_eq!(change(&NoGuard::default(), &target, affinity(0, 1)), Ok(()));
        let (mut now, mut all) = (0, 0);
        // SAFETY: the process is open during the call, and both numbers outlive it.
        unsafe { GetProcessAffinityMask(raw(&target.process), &raw mut now, &raw mut all) }
            .unwrap();
        assert_eq!(now, 1);

        let mut wrong = vec![(0, 0), (1, 1)];
        if all != usize::MAX {
            wrong.push((0, all as u64 + 1));
            wrong.push((0, u64::MAX));
        }
        for (group, mask) in wrong {
            let order = affinity(group, mask);
            // The plan says so already, and not only the result.
            let plan = pin(&NoGuard::default(), child.id(), order, &[]);
            assert_eq!(plan.err(), Some(Failure::Unsupported), "{order:?}");
            let result = change(&NoGuard::default(), &target, order);
            assert_eq!(result, Err(Failure::Unsupported), "{order:?}");
        }
    }
}
