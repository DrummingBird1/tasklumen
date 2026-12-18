//! Room for a list whose length nobody knows before.

use super::Block;
use crate::win::OrWhy;
use std::{mem, time::Duration};
use tasklumen_core::model::{Mono, Why};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::Foundation::{ERROR_NOT_ENOUGH_MEMORY, NTSTATUS, STATUS_INFO_LENGTH_MISMATCH},
};

const WORD: usize = size_of::<u64>();

/// Keeps its memory from one list to the next. It grows when the list does not fit, and gives
/// memory back when it has been much too big for a while.
#[derive(Debug, Default)]
pub(crate) struct Buffer {
    /// Numbers of 8 bytes, because some lists have to begin at an address that 8 divides.
    words: Vec<u64>,
    /// How many bytes the kernel wrote the last time.
    used: usize,
    /// Since when less than a quarter is used.
    roomy_since: Option<Mono>,
}

impl Buffer {
    const FIRST: usize = 1 << 20;
    /// No list is ever that long. A mistake must not take all the memory of the PC.
    const LIMIT: usize = 64 << 20;
    const TRIES: u32 = 3;
    const PATIENCE: Duration = Duration::from_secs(5 * 60);

    /// Asks for the list. `ask` is [`query`] with a class, or a function like it.
    ///
    /// Many programs can start between two attempts, so there are three.
    pub(crate) fn fill(
        &mut self,
        now: Mono,
        mut ask: impl FnMut(&mut [u64]) -> (NTSTATUS, usize),
    ) -> Result<Block<'_>, Why> {
        self.used = 0;
        if self.words.is_empty() {
            self.resize(Self::FIRST)?;
        }
        let mut more_tries = 1..Self::TRIES;
        let (mut status, mut length) = ask(&mut self.words);
        while status == STATUS_INFO_LENGTH_MISMATCH && more_tries.next().is_some() {
            // Some lists do not say how long they are.
            self.resize(if length > self.size() {
                length.saturating_add(length.div_euclid(4))
            } else {
                self.size().saturating_mul(2)
            })?;
            (status, length) = ask(&mut self.words);
        }
        status.or_why()?;
        self.used = length.min(self.size());
        self.shrink(now);
        Ok(self.block())
    }

    /// What the last call wrote. It is empty after a failure.
    pub(crate) fn block(&self) -> Block<'_> {
        Block::new(bytes(&self.words).get(..self.used).unwrap_or_default())
    }

    fn size(&self) -> usize {
        self.words.len().saturating_mul(WORD)
    }

    /// The content is lost.
    fn resize(&mut self, size: usize) -> Result<(), Why> {
        if size > Self::LIMIT {
            return ERROR_NOT_ENOUGH_MEMORY.or_why();
        }
        // The old memory goes first, so that both never exist at the same time.
        self.words = Vec::new();
        let count = size.div_ceil(WORD);
        if self.words.try_reserve_exact(count).is_err() {
            return ERROR_NOT_ENOUGH_MEMORY.or_why();
        }
        self.words.resize(count, 0);
        Ok(())
    }

    /// The content stays.
    fn shrink(&mut self, now: Mono) {
        let roomy = self.size() > Self::FIRST && self.used < self.size().div_euclid(4);
        if !roomy {
            self.roomy_since = None;
        } else if now.since(*self.roomy_since.get_or_insert(now)) > Self::PATIENCE {
            let size = self.used.saturating_mul(2).max(Self::FIRST);
            self.words.truncate(size.div_ceil(WORD));
            self.words.shrink_to_fit();
            self.roomy_since = None;
        }
    }
}

/// Two buffers that are used in turn, so that a list can be compared with the one before.
#[derive(Debug, Default)]
pub(crate) struct Pair {
    newer: Buffer,
    older: Buffer,
}

impl Pair {
    /// Asks for the next list. After a failure, the last good one is still [`Self::newer`].
    pub(crate) fn fill(
        &mut self,
        now: Mono,
        ask: impl FnMut(&mut [u64]) -> (NTSTATUS, usize),
    ) -> Result<(), Why> {
        self.older.fill(now, ask)?;
        mem::swap(&mut self.newer, &mut self.older);
        Ok(())
    }

    pub(crate) fn newer(&self) -> Block<'_> {
        self.newer.block()
    }

    /// Empty after the first list, and after a failure.
    pub(crate) fn older(&self) -> Block<'_> {
        self.older.block()
    }
}

/// Asks the kernel for one kind of information. Returns what it said, and how many bytes it wrote
/// or would need. Some kinds want a certain length, so that the caller has to choose it well.
pub(crate) fn query(class: SYSTEM_INFORMATION_CLASS, buffer: &mut [u64]) -> (NTSTATUS, usize) {
    let room = u32::try_from(size_of_val(buffer)).unwrap_or(u32::MAX);
    let mut length = 0;
    // SAFETY: the kernel writes no more than `room` bytes, all of which are in the buffer, and one
    // number into `length`. Every content is good for a list of numbers.
    let status =
        unsafe { NtQuerySystemInformation(class, buffer.as_mut_ptr().cast(), room, &mut length) };
    (status, length as usize)
}

/// The memory of a list of numbers, byte by byte.
pub(crate) fn bytes(words: &[u64]) -> &[u8] {
    // SAFETY: the bytes are the same memory, and every byte of a number has a value.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
}

/// The same, to write into. Every content is good for a list of numbers.
pub(crate) fn bytes_mut(words: &mut [u64]) -> &mut [u8] {
    // SAFETY: the bytes are the same memory, and nobody else can use it meanwhile.
    unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast(), size_of_val(words)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::take_error_number;
    use std::cell::Cell;
    use windows::{
        Wdk::System::SystemInformation::{SystemBasicInformation, SystemProcessInformation},
        Win32::Foundation::{STATUS_ACCESS_DENIED, STATUS_SUCCESS},
    };

    /// A kernel whose list has this many bytes, all with the same value.
    fn list(length: usize, value: u8) -> impl FnMut(&mut [u64]) -> (NTSTATUS, usize) {
        move |buffer| {
            if length > size_of_val(buffer) {
                return (STATUS_INFO_LENGTH_MISMATCH, length);
            }
            buffer.fill(u64::from_le_bytes([value; 8]));
            (STATUS_SUCCESS, length)
        }
    }

    #[test]
    fn the_buffer_grows_until_the_list_fits() {
        let mut buffer = Buffer::default();
        assert_eq!(buffer.block().len(), 0);
        let length = 5 << 20;
        let block = buffer.fill(Mono(0), list(length, 7)).unwrap();
        assert_eq!((block.len(), block.u8(length - 1)), (length, Some(7)));
        assert_eq!(buffer.size(), length + length / 4);
        // A longer list still fits without a second attempt.
        let calls = Cell::new(0);
        let mut longer = list(length + 100, 8);
        let count = |buffer: &mut [u64]| {
            calls.set(calls.get() + 1);
            longer(buffer)
        };
        buffer.fill(Mono(0), count).unwrap();
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_list_that_never_fits_ends_after_three_attempts() {
        let mut buffer = Buffer::default();
        let mut calls = 0;
        // It grows faster than the buffer, and once it does not say how long it is.
        let result = buffer.fill(Mono(0), |buffer| {
            calls += 1;
            let length = if calls == 1 {
                0
            } else {
                size_of_val(buffer) * 2
            };
            (STATUS_INFO_LENGTH_MISMATCH, length)
        });
        assert_eq!(result.err(), Some(Why::SourceFailed));
        assert_eq!((calls, buffer.block().len()), (3, 0));
        assert_eq!(take_error_number(), Some(0xD000_0004));
    }

    #[test]
    fn nothing_makes_it_take_all_the_memory() {
        let mut buffer = Buffer::default();
        for length in [Buffer::LIMIT, usize::MAX] {
            assert!(buffer.fill(Mono(0), list(length, 0)).is_err());
            assert!(buffer.size() <= Buffer::FIRST);
        }
        // It still works afterwards.
        assert!(buffer.fill(Mono(0), list(10, 0)).is_ok());
    }

    #[test]
    fn memory_is_given_back_after_a_while() {
        let mut buffer = Buffer::default();
        let minute = |minutes: u64| Mono(minutes * 60_000);
        buffer.fill(minute(0), list(20 << 20, 1)).unwrap();
        let big = buffer.size();
        for time in 1..=6 {
            buffer.fill(minute(time), list(2 << 20, 2)).unwrap();
            assert_eq!(buffer.size(), big);
        }
        // One long list in between, and the time begins again.
        buffer.fill(minute(7), list(19 << 20, 3)).unwrap();
        buffer.fill(minute(8), list(2 << 20, 4)).unwrap();
        buffer.fill(minute(13), list(2 << 20, 4)).unwrap();
        assert_eq!(buffer.size(), big);
        let block = buffer.fill(minute(14), list(2 << 20, 5)).unwrap();
        assert_eq!((block.len(), block.u8((2 << 20) - 1)), (2 << 20, Some(5)));
        assert_eq!(buffer.size(), 4 << 20);
    }

    #[test]
    fn a_failure_leaves_the_last_good_list() {
        let mut pair = Pair::default();
        pair.fill(Mono(0), list(10, 1)).unwrap();
        assert_eq!(pair.older().len(), 0);
        pair.fill(Mono(0), list(20, 2)).unwrap();
        let first = |pair: &Pair| (pair.newer().u8(0), pair.older().u8(0));
        assert_eq!(first(&pair), (Some(2), Some(1)));
        let denied = pair.fill(Mono(0), |_| (STATUS_ACCESS_DENIED, 0));
        assert_eq!(denied, Err(Why::AccessDenied));
        assert_eq!(first(&pair), (Some(2), None));
    }

    #[test]
    fn the_real_kernel_answers() {
        let mut buffer = Buffer::default();
        let ask = |buffer: &mut [u64]| query(SystemProcessInformation, buffer);
        // The first entry says where the second one begins.
        let block = buffer.fill(Mono(0), ask).unwrap();
        assert!(block.len() > 10_000);
        assert!(block.rest(block.u32(0).unwrap() as usize).is_some());

        // This kind has a fixed length of 64 bytes.
        let mut basic = [0; 8];
        let (status, length) = query(SystemBasicInformation, &mut basic);
        assert_eq!((status, length), (STATUS_SUCCESS, 64));
        assert_eq!(Block::new(bytes(&basic)).u32(8), Some(4096));
        assert!(query(SystemBasicInformation, &mut basic[..1]).0.is_err());
    }
}
