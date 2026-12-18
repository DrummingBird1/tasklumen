//! Reads the lists that the kernel writes: processes, processors and memory.
//!
//! The kernel gives a block of bytes in which every entry says where the next one begins. Nothing
//! in it is trusted: each number is read only after a check that it lies inside of the block.

mod buffer;
mod reader;

/// The list of all processes.
pub(crate) mod processes;
/// The processors, and what is moved between memory and disk.
pub(crate) mod system;

pub(crate) use buffer::{Buffer, Pair, bytes, bytes_mut, query};
pub(crate) use reader::Block;
