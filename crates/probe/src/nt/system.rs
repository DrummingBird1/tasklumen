//! The processors, and what is moved between memory and disk.

use super::{Block, buffer::bytes, query};
use crate::{late::sampling::query_group, win::OrWhy, win::sampling::processor_groups};
use tasklumen_core::model::{
    Ticks, Why,
    raw::{RawLp, RawPaging},
};
use windows::Wdk::System::SystemInformation::{
    SYSTEM_INFORMATION_CLASS, SystemPerformanceInformation, SystemProcessorPerformanceInformation,
};

const WORD: usize = size_of::<u64>();
/// The bytes of the kernel about one processor.
const PROCESSOR: usize = 48;
/// The most processors in one group. The kernel wants room for whole processors.
const ROOM: usize = 64 * PROCESSOR / WORD;

/// What each logical processor did, group by group.
pub(crate) fn processors() -> Result<Vec<RawLp>, Why> {
    let class = SystemProcessorPerformanceInformation;
    let mut room = [0; ROOM];
    let groups = processor_groups();
    let mut all = Vec::with_capacity(usize::from(groups).saturating_mul(64));
    for group in 0..groups {
        // Without a group, the kernel tells only about the one in which this thread runs.
        let (status, length) = if groups == 1 {
            query(class, &mut room)
        } else {
            query_group(class, group, &mut room)
        };
        status.or_why()?;
        all.extend(processor_rows(written(&room, length)).ok_or(Why::SourceFailed)?);
    }
    Ok(all)
}

fn processor_rows(list: Block<'_>) -> Option<Vec<RawLp>> {
    let count = list.len().div_euclid(PROCESSOR);
    if count == 0 {
        return None;
    }
    list.entries(0, count, PROCESSOR)?
        .map(|row| {
            let time = |place| row.u64(place).map(Ticks);
            Some(RawLp {
                idle: time(0x00)?,
                kernel: time(0x08)?,
                user: time(0x10)?,
                dpc: time(0x18)?,
                interrupt: time(0x20)?,
            })
        })
        .collect()
}

/// Whether a hypervisor runs below this Windows.
pub(crate) fn hypervisor_is_there() -> Result<bool, Why> {
    /// Microsoft gives it no name.
    const HYPERVISOR: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(91);
    let mut room = [0; 16 / WORD];
    let (status, length) = query(HYPERVISOR, &mut room);
    status.or_why()?;
    let present = written(&room, length).u8(2).ok_or(Why::SourceFailed)?;
    Ok(present != 0)
}

/// How often something was read from the disk because it was not in memory.
pub(crate) fn paging() -> Result<RawPaging, Why> {
    let mut room = [0; 1024 / WORD];
    let (status, length) = query(SystemPerformanceInformation, &mut room);
    status.or_why()?;
    paging_of(written(&room, length)).ok_or(Why::SourceFailed)
}

fn paging_of(block: Block<'_>) -> Option<RawPaging> {
    Some(RawPaging {
        pages_read: block.u32(0x50)?,
        read_ops: block.u32(0x54)?,
        pages_written: block.u32(0x60)?,
    })
}

fn written(words: &[u64], length: usize) -> Block<'_> {
    let bytes = bytes(words);
    Block::new(bytes.get(..length).unwrap_or(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::logical_processors;

    #[test]
    fn every_processor_of_this_pc_is_there() {
        let all = processors().unwrap();
        assert_eq!(all.len(), logical_processors() as usize);
        for one in &all {
            assert!(one.kernel >= one.idle, "{one:?}");
            assert!(one.user > Ticks(0), "{one:?}");
        }
        assert!(paging().unwrap().pages_read > 0);
    }

    #[test]
    fn a_short_answer_is_no_answer() {
        assert!(processor_rows(Block::new(&[0; PROCESSOR - 1])).is_none());
        assert_eq!(processor_rows(Block::new(&[0; 100])).unwrap().len(), 2);
        assert!(paging_of(Block::new(&[0; 0x63])).is_none());
        assert!(paging_of(Block::new(&[0; 0x64])).is_some());
    }

    #[test]
    fn each_number_comes_from_its_place() {
        let words: Vec<u8> = (1..=6_u64).flat_map(u64::to_le_bytes).collect();
        let expected = RawLp {
            idle: Ticks(1),
            kernel: Ticks(2),
            user: Ticks(3),
            dpc: Ticks(4),
            interrupt: Ticks(5),
        };
        assert_eq!(processor_rows(Block::new(&words)), Some(vec![expected]));
    }
}
