//! Graphics cards, asked through the kernel. So no library for graphics has to be loaded, which
//! would bring the whole driver into this process.

use super::{GpuAdapter, OrWhy, text, wide};
use std::ffi::c_void;
use tasklumen_core::model::{Why, raw::RawGpuMem};
use windows::{
    Wdk::Graphics::Direct3D::{
        D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERTYPE, D3DKMT_ENUMADAPTERS2,
        D3DKMT_NODEMETADATA, D3DKMT_OPENADAPTERFROMDEVICENAME, D3DKMT_OPENADAPTERFROMLUID,
        D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
        D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_QUERY_NODE,
        D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT, D3DKMT_QUERYSTATISTICS_SEGMENT,
        D3DKMT_QUERYSTATISTICS_TYPE, D3DKMT_SEGMENTSIZEINFO, D3DKMTEnumAdapters2,
        D3DKMTOpenAdapterFromDeviceName, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
        D3DKMTQueryStatistics, DXGK_ENGINE_TYPE, KMTQAITYPE_ADAPTERPERFDATA,
        KMTQAITYPE_ADAPTERTYPE, KMTQAITYPE_GETSEGMENTSIZE, KMTQAITYPE_NODEMETADATA,
        KMTQUERYADAPTERINFOTYPE,
    },
    Win32::Foundation::LUID,
    core::PCWSTR,
};

/// A card, or anything else that looks like one to Windows.
#[derive(Debug)]
pub(crate) struct Card {
    adapter: GpuAdapter,
    pub(crate) luid: u64,
}

impl Card {
    /// All of them.
    pub(crate) fn all() -> Result<Vec<Self>, Why> {
        let mut question = D3DKMT_ENUMADAPTERS2::default();
        // SAFETY: without a list, Windows only writes how many there are.
        unsafe { D3DKMTEnumAdapters2(&mut question) }.or_why()?;
        let mut list = vec![D3DKMT_ADAPTERINFO::default(); question.NumAdapters as usize];
        question.pAdapters = list.as_mut_ptr();
        // SAFETY: Windows writes no more than the list has room for, and then says how many it
        // wrote.
        unsafe { D3DKMTEnumAdapters2(&mut question) }.or_why()?;
        list.truncate(question.NumAdapters as usize);
        let card = |info: &D3DKMT_ADAPTERINFO| Self {
            // SAFETY: Windows opened each of them for this list, and nobody else closes it.
            adapter: unsafe { GpuAdapter::own(info.hAdapter) },
            luid: number(info.AdapterLuid),
        };
        Ok(list.iter().map(card).collect())
    }

    pub(crate) fn open(luid: u64) -> Result<Self, Why> {
        let mut question = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: parts(luid),
            hAdapter: 0,
        };
        // SAFETY: Windows reads and writes one structure.
        unsafe { D3DKMTOpenAdapterFromLuid(&mut question) }.or_why()?;
        Ok(Self {
            // SAFETY: it was opened just now.
            adapter: unsafe { GpuAdapter::own(question.hAdapter) },
            luid,
        })
    }

    /// The card behind a path of the device manager.
    pub(crate) fn of_interface(path: &str) -> Result<Self, Why> {
        let path = wide(path);
        let mut question = D3DKMT_OPENADAPTERFROMDEVICENAME {
            pDeviceName: PCWSTR(path.as_ptr()),
            ..Default::default()
        };
        // SAFETY: the path ends with a zero and lives as long as the call.
        unsafe { D3DKMTOpenAdapterFromDeviceName(&mut question) }.or_why()?;
        Ok(Self {
            // SAFETY: it was opened just now.
            adapter: unsafe { GpuAdapter::own(question.hAdapter) },
            luid: number(question.AdapterLuid),
        })
    }

    pub(crate) fn nature(&self) -> Result<Nature, Why> {
        let mut kind = D3DKMT_ADAPTERTYPE::default();
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(KMTQAITYPE_ADAPTERTYPE, &mut kind) }?;
        // SAFETY: both ways to see it are numbers.
        let flags = unsafe { kind.Anonymous.Value };
        let has = |bit: u32| flags >> bit & 1 == 1;
        Ok(Nature {
            // A program that draws, or a screen that is only sent somewhere.
            hardware: !has(2) && !has(6),
            renders: has(0),
            only_computes: has(11),
        })
    }

    /// Bytes of its own memory.
    pub(crate) fn memory_size(&self) -> Result<u64, Why> {
        let mut size = D3DKMT_SEGMENTSIZEINFO::default();
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(KMTQAITYPE_GETSEGMENTSIZE, &mut size) }?;
        Ok(size.DedicatedVideoMemorySize)
    }

    /// What one of its engines is for, and the name that the driver gives it.
    pub(crate) fn engine(&self, number: u32) -> Result<(DXGK_ENGINE_TYPE, String), Why> {
        let mut answer = D3DKMT_NODEMETADATA {
            // The upper half is for several cards that work as one.
            NodeOrdinalAndAdapterIndex: number & 0xFFFF,
            ..Default::default()
        };
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(KMTQAITYPE_NODEMETADATA, &mut answer) }?;
        // They are copied, because the structure has no gaps and nothing in it may be borrowed.
        let data = answer.NodeData;
        let (kind, name) = (data.EngineType, data.FriendlyName);
        Ok((kind, text(&name)))
    }

    pub(crate) fn sensors(&self) -> Result<D3DKMT_ADAPTER_PERFDATA, Why> {
        let mut answer = D3DKMT_ADAPTER_PERFDATA::default();
        // SAFETY: this is the structure for this question.
        unsafe { self.ask(KMTQAITYPE_ADAPTERPERFDATA, &mut answer) }?;
        Ok(answer)
    }

    /// # Safety
    ///
    /// `T` is what Windows writes for this question, and every content of it is valid.
    unsafe fn ask<T>(&self, question: KMTQUERYADAPTERINFOTYPE, answer: &mut T) -> Result<(), Why> {
        let mut question = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.adapter.raw(),
            Type: question,
            pPrivateDriverData: (&raw mut *answer).cast::<c_void>(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        // SAFETY: the card is open, and Windows writes no more than the answer has room for.
        unsafe { D3DKMTQueryAdapterInfo(&mut question) }.or_why()
    }
}

/// What kind of card it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Nature {
    pub(crate) hardware: bool,
    pub(crate) renders: bool,
    /// A processor for AI. It cannot draw anything.
    pub(crate) only_computes: bool,
}

/// How many engines and how many parts of memory the card has.
pub(crate) fn parts_of(luid: u64) -> Result<(u32, u32), Why> {
    let answer = statistics(luid, D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?;
    // SAFETY: this is the part that Windows writes for this question, and it has only numbers.
    let info = unsafe { &answer.QueryResult.AdapterInformation };
    Ok((info.NodeCount, info.NbSegments))
}

/// How long this engine has been busy, in units of 100 ns.
pub(crate) fn running_time(luid: u64, engine: u32) -> Result<u64, Why> {
    let answer = statistics(luid, D3DKMT_QUERYSTATISTICS_NODE, engine)?;
    // SAFETY: this is the part that Windows writes for this question, and it has only numbers.
    let time = unsafe {
        answer
            .QueryResult
            .NodeInformation
            .GlobalInformation
            .RunningTime
    };
    Ok(count(time))
}

/// The driver of an NVIDIA GeForce RTX 4070 SUPER (32.0.16.2147) began the count of its engine that
/// draws at -1536 s, and from there it grew as it should. Only the growth between two readings is
/// used, and that stays right when the number is read as one that wraps around.
fn count(time: i64) -> u64 {
    time.cast_unsigned()
}

/// Bytes in use: of the card's own memory, and of the main memory.
pub(crate) fn memory_in_use(luid: u64, segments: u32) -> Result<RawGpuMem, Why> {
    let mut sum = RawGpuMem::default();
    for segment in 0..segments {
        let answer = statistics(luid, D3DKMT_QUERYSTATISTICS_SEGMENT, segment)?;
        // SAFETY: this is the part that Windows writes for this question, and it has only numbers.
        let info = unsafe { &answer.QueryResult.SegmentInformation };
        let part = if info.Aperture == 0 {
            &mut sum.dedicated
        } else {
            &mut sum.shared
        };
        *part = part.saturating_add(info.BytesResident);
    }
    Ok(sum)
}

fn statistics(
    luid: u64,
    question: D3DKMT_QUERYSTATISTICS_TYPE,
    number: u32,
) -> Result<D3DKMT_QUERYSTATISTICS, Why> {
    let mut answer = D3DKMT_QUERYSTATISTICS {
        Type: question,
        AdapterLuid: parts(luid),
        ..Default::default()
    };
    if question == D3DKMT_QUERYSTATISTICS_NODE {
        answer.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: number };
    } else {
        answer.Anonymous.QuerySegment = D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT { SegmentId: number };
    }
    // SAFETY: Windows reads the question and writes the answer into the same structure. The pointer
    // allows both, although the type of the function says otherwise.
    unsafe { D3DKMTQueryStatistics(&raw mut answer) }.or_why()?;
    Ok(answer)
}

pub(crate) fn number(luid: LUID) -> u64 {
    u64::from(luid.HighPart.cast_unsigned()) << 32 | u64::from(luid.LowPart)
}

fn parts(luid: u64) -> LUID {
    LUID {
        HighPart: (luid >> 32) as i32,
        LowPart: luid as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_of_a_card_survives_both_ways() {
        for luid in [0, 70_295, 0xFFFF_FFFF_0000_0001, u64::MAX] {
            assert_eq!(number(parts(luid)), luid);
        }
    }

    /// Two readings of that card, 11 s apart.
    #[test]
    fn a_count_that_began_below_zero_still_grows() {
        let (before, now) = (count(-15_357_304_862), count(-15_357_300_158));
        assert_eq!(now.checked_sub(before), Some(4_704));
        assert_eq!(count(0).checked_sub(count(-1)), None);
        assert_eq!(count(7), 7);
    }

    /// Every PC has at least the card that is only a program.
    #[test]
    fn every_card_says_what_it_is() {
        let cards = Card::all().unwrap();
        assert!(!cards.is_empty());
        for card in cards {
            card.nature().unwrap();
            assert_eq!(Card::open(card.luid).unwrap().luid, card.luid);
        }
        assert!(Card::open(u64::MAX).is_err());
    }
}
