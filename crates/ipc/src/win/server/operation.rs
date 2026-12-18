//! One read, write or wait on a pipe that Windows carries out while the thread goes on.

use super::Pipe;
use crate::win::error::{Context, Result, WinError};
use crate::win::event::Event;
use crate::win::handle::raw;
use std::os::windows::io::{AsHandle, BorrowedHandle};
use windows::Win32::Foundation::{
    ERROR_BUSY, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::ConnectNamedPipe;

/// The thread that begins it must live until it is over. Windows stops what an ended thread has
/// begun, with the error `ERROR_OPERATION_ABORTED`.
#[derive(Debug)]
pub(crate) struct Operation {
    pipe: Pipe,
    /// Set when the operation is over.
    over: Event,
    /// Windows writes into it while the operation runs. It comes from a `Box` and goes with us.
    state: *mut OVERLAPPED,
    /// The same holds for this: nobody else touches it while the operation runs.
    buffer: Vec<u8>,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Running(&'static str),
    /// The client was faster than we were, so Windows had nothing to do.
    Connected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Nothing has been begun.
    Idle,
    Running,
    /// It has moved this many bytes. This is said once.
    Done(usize),
}

impl Operation {
    pub(crate) fn new(pipe: &Pipe) -> Result<Self> {
        Ok(Self {
            pipe: pipe.clone(),
            over: Event::unnamed()?,
            state: Box::into_raw(Box::default()),
            buffer: Vec::new(),
            phase: Phase::Idle,
        })
    }

    /// Waits for a client.
    pub(crate) fn connect(&mut self) -> Result<()> {
        // SAFETY: `begin` promises that the pipe is open, and that the state stays where it is
        // until the operation is over.
        let result = self.begin("wait for a client", |pipe, state, _| unsafe {
            ConnectNamedPipe(pipe, Some(state))
        });
        match result {
            // He may even have gone again. The first read will tell.
            Err(error) if error.is(ERROR_PIPE_CONNECTED) || error.is(ERROR_NO_DATA) => {
                self.phase = Phase::Connected;
                self.over.set()
            }
            result => result,
        }
    }

    /// Reads up to `most` bytes. Afterwards they are in [`Operation::bytes`].
    pub(crate) fn read(&mut self, most: usize) -> Result<()> {
        // SAFETY: as above, and the same is promised for the buffer.
        self.begin("read from a pipe", |pipe, state, buffer| unsafe {
            buffer.resize(most, 0);
            ReadFile(pipe, Some(buffer), None, Some(state))
        })
    }

    pub(crate) fn write(&mut self, bytes: Vec<u8>) -> Result<()> {
        // SAFETY: as above.
        self.begin("write to a pipe", |pipe, state, buffer| unsafe {
            *buffer = bytes;
            WriteFile(pipe, Some(buffer), None, Some(state))
        })
    }

    /// `call` gets an open pipe, and a state and a buffer that stay where they are until the
    /// operation is over.
    fn begin(
        &mut self,
        what: &'static str,
        call: impl FnOnce(HANDLE, *mut OVERLAPPED, &mut Vec<u8>) -> windows::core::Result<()>,
    ) -> Result<()> {
        if self.phase != Phase::Idle {
            return Err(WinError::new(what, ERROR_BUSY));
        }
        self.over.reset()?;
        let fresh = OVERLAPPED {
            hEvent: raw(&self.over),
            ..Default::default()
        };
        // SAFETY: the pointer comes from a `Box`, and Windows does not use it now.
        unsafe { self.state.write(fresh) };
        match call(raw(&self.pipe), self.state, &mut self.buffer).context(what) {
            Err(error) if !error.is(ERROR_IO_PENDING) => Err(error),
            // If it is over already, the event is set and the result waits in the state.
            _ => {
                self.phase = Phase::Running(what);
                Ok(())
            }
        }
    }

    /// Does not wait. After an error the operation is over as well.
    pub(crate) fn progress(&mut self) -> Result<Progress> {
        let what = match self.phase {
            Phase::Idle => return Ok(Progress::Idle),
            Phase::Connected => {
                self.phase = Phase::Idle;
                return Ok(Progress::Done(0));
            }
            Phase::Running(what) => what,
        };
        let mut count = 0;
        let result = self.result(&mut count, false).context(what);
        if result.is_err_and(|error| error.is(ERROR_IO_INCOMPLETE)) {
            return Ok(Progress::Running);
        }
        self.phase = Phase::Idle;
        result.map(|()| Progress::Done(count as usize))
    }

    fn result(&self, count: &mut u32, wait: bool) -> windows::core::Result<()> {
        // SAFETY: the pipe is open, the state belongs to an operation that was begun on it, and
        // the number outlives the call.
        unsafe { GetOverlappedResult(raw(&self.pipe), self.state, count, wait) }
    }

    /// What the last read has brought, if it is over.
    pub(crate) fn bytes(&self) -> &[u8] {
        match self.phase {
            Phase::Running(_) => &[],
            _ => &self.buffer,
        }
    }
}

/// Signalled when the operation is over.
impl AsHandle for Operation {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.over.as_handle()
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if let Phase::Running(_) = self.phase {
            // SAFETY: the pipe is open, and the state belongs to the operation that runs on it.
            let _ = unsafe { CancelIoEx(raw(&self.pipe), Some(self.state)) };
            // Windows may write until this returns, so nothing can be freed before.
            let _ = self.result(&mut 0, true);
        }
        // SAFETY: the pointer comes from a `Box`, and no operation uses it any more.
        drop(unsafe { Box::from_raw(self.state) });
    }
}

// SAFETY: the pointer leads to memory that only this value uses. Windows does not mind which
// thread asks for the result.
unsafe impl Send for Operation {}
