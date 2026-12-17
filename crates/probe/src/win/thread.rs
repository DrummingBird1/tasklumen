//! Threads of Tasklumen itself.

use super::Handle;
#[cfg(test)]
use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows::{
    Win32::{
        Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
            Threading::{
                GetCurrentProcess, GetCurrentThread, SetThreadInformation, SetThreadPriority,
                THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
                THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_BELOW_NORMAL,
                THREAD_PRIORITY_NORMAL, ThreadPowerThrottling,
            },
            WindowsProgramming::QueryThreadCycleTime,
        },
    },
    core::Result,
};

/// How much a thread may disturb other programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effort {
    /// At full speed, also on battery: somebody waits, or the PC is so busy that it must not wait
    /// behind the others.
    Full,
    /// Behind the others.
    Low,
    /// Behind the others, and at the speed that needs the least power.
    Eco,
}

/// One of our threads, so that another one can change its priority.
#[derive(Debug)]
pub(crate) struct Thread(Handle);

impl Thread {
    pub(crate) fn current() -> Result<Self> {
        let mut thread = HANDLE::default();
        // SAFETY: both handles always mean the calling process and thread. Windows writes a new
        // handle into `thread`, which belongs to nobody yet.
        unsafe {
            let process = GetCurrentProcess();
            let own = GetCurrentThread();
            let same = DUPLICATE_SAME_ACCESS;
            DuplicateHandle(process, own, process, &mut thread, 0, false, same)?;
            Ok(Self(Handle::own(thread)))
        }
    }

    pub(crate) fn set_effort(&self, effort: Effort) {
        const SPEED: u32 = THREAD_POWER_THROTTLING_EXECUTION_SPEED;
        let (priority, ours, slow) = match effort {
            Effort::Full => (THREAD_PRIORITY_NORMAL, SPEED, 0),
            Effort::Low => (THREAD_PRIORITY_BELOW_NORMAL, 0, 0),
            Effort::Eco => (THREAD_PRIORITY_BELOW_NORMAL, SPEED, SPEED),
        };
        let throttling = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: ours,
            StateMask: slow,
        };
        let size = size_of_val(&throttling) as u32;
        // SAFETY: the handle is open, and Windows reads `size` bytes of `throttling`.
        let set = unsafe {
            SetThreadPriority(self.0.raw(), priority).and(SetThreadInformation(
                self.0.raw(),
                ThreadPowerThrottling,
                (&raw const throttling).cast(),
                size,
            ))
        };
        // The thread works all the same, only not as considerately or not as fast.
        if let Err(error) = set {
            log::warn!("the effort of a thread did not change: {error}");
        }
    }
}

/// Processor cycles that the calling thread has used. The clocks of Windows for processor time are
/// too coarse for a call that takes a millisecond.
pub(crate) fn thread_cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the handle always means the calling thread, and Windows writes one number.
    let read = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    read.map_or(0, |()| cycles)
}

/// What [`thread_cycles`] counts, for all threads of this program together.
#[cfg(test)]
pub(crate) fn process_cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the handle always means the calling process, and Windows writes one number.
    let read = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    read.map_or(0, |()| cycles)
}

/// Without this, Windows can show a message when a thread asks an empty card reader.
pub(crate) fn silence_error_dialogs() {
    // SAFETY: it changes only the calling thread, and the old mode is not wanted.
    let set = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    debug_assert!(set.is_ok(), "{set:?}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, thread};
    use windows::Win32::System::Threading::GetThreadPriority;

    #[test]
    fn another_thread_can_change_the_effort() {
        // In a thread of its own, because it stays changed.
        let priority = thread::spawn(|| {
            silence_error_dialogs();
            let own = Thread::current().unwrap();
            thread::scope(|scope| {
                scope.spawn(|| own.set_effort(Effort::Eco));
            });
            // SAFETY: the handle always means the calling thread.
            unsafe { GetThreadPriority(GetCurrentThread()) }
        });
        assert_eq!(priority.join().unwrap(), THREAD_PRIORITY_BELOW_NORMAL.0);
    }

    #[test]
    fn work_costs_cycles() {
        let before = thread_cycles();
        assert!(before > 0);
        (0..10_000_u64).for_each(|number| {
            black_box(number);
        });
        assert!(thread_cycles() > before);
    }
}
