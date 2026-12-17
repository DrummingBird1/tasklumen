//! Frames over one end of a pipe, for both sides.
//!
//! Nothing here waits, because the thread that uses a pipe waits for other things at the same time,
//! such as the end of the program on the other side.

use super::Pipe;
use super::operation::{Operation, Progress};
use crate::frame::{Frame, FrameError, FrameReader, HEADER, MAX_C2S, Side};
use crate::win::error::{Result as WinResult, WinError};
use std::ops::Range;
use std::os::windows::io::{AsHandle, BorrowedHandle};
use windows::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_NOT_CONNECTED,
};

/// How much an end of a pipe holds before its writer has to wait.
pub(super) const PIPE_BUFFER: u32 = 64 * 1024;

/// Why a pipe is of no use any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The other side has closed it, or its program has ended.
    Closed,
    /// The other side has sent what it must not send.
    Protocol(FrameError),
    Windows(WinError),
}

impl From<WinError> for Ended {
    fn from(error: WinError) -> Self {
        let closed = [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED];
        if closed.into_iter().any(|code| error.is(code)) {
            Self::Closed
        } else {
            Self::Windows(error)
        }
    }
}

impl From<FrameError> for Ended {
    fn from(error: FrameError) -> Self {
        Self::Protocol(error)
    }
}

#[derive(Debug)]
pub struct Channel {
    reading: Operation,
    writing: Operation,
    reader: FrameReader,
    /// What has arrived and has not been looked at.
    rest: Range<usize>,
    /// How much to read at once.
    piece: usize,
}

impl Channel {
    /// `side` is ours.
    pub fn new(pipe: &Pipe, side: Side) -> WinResult<Self> {
        Ok(Self {
            reading: Operation::new(pipe)?,
            writing: Operation::new(pipe)?,
            reader: FrameReader::new(side),
            rest: 0..0,
            piece: match side {
                Side::Server => (MAX_C2S as usize).saturating_add(HEADER),
                Side::Client => PIPE_BUFFER as usize,
            },
        })
    }

    /// The next frame that is complete. `None`: not yet. Then [`Channel::readable`] is signalled
    /// when it is worth asking again.
    pub fn receive(&mut self) -> Result<Option<Frame>, Ended> {
        loop {
            while !self.rest.is_empty() {
                if let Some(frame) = self.put_together()? {
                    return Ok(Some(frame));
                }
            }
            match self.reading.progress() {
                Ok(Progress::Idle) => self.reading.read(self.piece)?,
                Ok(Progress::Running) => return Ok(None),
                // Somebody has written nothing at all. None of our programs does that.
                Ok(Progress::Done(0)) => return Err(Ended::Closed),
                Ok(Progress::Done(count)) => self.rest = 0..count,
                // The thread that began the read has ended. Nothing is lost.
                Err(error) if error.is(ERROR_OPERATION_ABORTED) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn put_together(&mut self) -> Result<Option<Frame>, FrameError> {
        let place = self.reader.space();
        let new = self.reading.bytes().get(self.rest.clone());
        let new = new.unwrap_or_default();
        let count = place.len().min(new.len());
        if let (Some(place), Some(new)) = (place.get_mut(..count), new.get(..count)) {
            place.copy_from_slice(new);
        }
        self.rest.start = self.rest.start.saturating_add(count);
        self.reader.filled(count)
    }

    pub fn readable(&self) -> BorrowedHandle<'_> {
        self.reading.as_handle()
    }

    /// Begins to send one frame. As long as [`Channel::is_sending`], this is an error.
    pub fn send(&mut self, frame: Vec<u8>) -> Result<(), Ended> {
        self.is_sending()?;
        Ok(self.writing.write(frame)?)
    }

    /// Whether the last frame is still on its way. [`Channel::sent`] is signalled when it is worth
    /// asking again.
    pub fn is_sending(&mut self) -> Result<bool, Ended> {
        Ok(self.writing.progress()? == Progress::Running)
    }

    pub fn sent(&self) -> BorrowedHandle<'_> {
        self.writing.as_handle()
    }
}
