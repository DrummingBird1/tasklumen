//! The performance counters of Windows.

use super::Function;
use crate::win::{OrWhy, PdhQuery, text, wide};
use std::slice;
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::WIN32_ERROR,
        System::Performance::{
            PDH_ACCESS_DENIED, PDH_CALC_NEGATIVE_DENOMINATOR, PDH_CALC_NEGATIVE_TIMEBASE,
            PDH_CALC_NEGATIVE_VALUE, PDH_CSTATUS_INVALID_DATA, PDH_CSTATUS_NEW_DATA,
            PDH_CSTATUS_NO_COUNTER, PDH_CSTATUS_NO_INSTANCE, PDH_CSTATUS_NO_OBJECT,
            PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER,
            PDH_HQUERY, PDH_INVALID_DATA, PDH_MORE_DATA, PDH_NO_DATA, PDH_RAW_COUNTER_ITEM_W,
        },
    },
    core::PCWSTR,
};

type Open = unsafe extern "system" fn(PCWSTR, usize, *mut PDH_HQUERY) -> u32;
type Add = unsafe extern "system" fn(PDH_HQUERY, PCWSTR, usize, *mut PDH_HCOUNTER) -> u32;
type Collect = unsafe extern "system" fn(PDH_HQUERY) -> u32;
type List =
    unsafe extern "system" fn(PDH_HCOUNTER, *mut u32, *mut u32, *mut PDH_RAW_COUNTER_ITEM_W) -> u32;
type Format =
    unsafe extern "system" fn(PDH_HCOUNTER, PDH_FMT, *mut u32, *mut PDH_FMT_COUNTERVALUE) -> u32;

// SAFETY: these are the types of the functions.
static OPEN: Function<Open> = unsafe { Function::new("pdh.dll", c"PdhOpenQueryW") };
// SAFETY: as above.
static ADD: Function<Add> = unsafe { Function::new("pdh.dll", c"PdhAddEnglishCounterW") };
// SAFETY: as above.
static COLLECT: Function<Collect> = unsafe { Function::new("pdh.dll", c"PdhCollectQueryData") };
// SAFETY: as above.
static LIST: Function<List> = unsafe { Function::new("pdh.dll", c"PdhGetRawCounterArrayW") };
// SAFETY: as above.
static FORMAT: Function<Format> =
    unsafe { Function::new("pdh.dll", c"PdhGetFormattedCounterValue") };

/// Without it, Windows cuts off everything above 100 percent.
const NO_LIMIT: PDH_FMT = PDH_FMT(0x8000);

/// Some counters that are read together. The first reading loads parts of Windows, so it is slow.
#[derive(Debug)]
pub(crate) struct Counters {
    /// They end together with the query.
    counters: Vec<PDH_HCOUNTER>,
    query: PdhQuery,
    /// For [`Self::instances`].
    room: Vec<u64>,
}

/// Of one thing that a counter counts, for example one process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Instance {
    pub(crate) name: String,
    pub(crate) value: i64,
    /// For a counter that measures a time, the clock that belongs to the value.
    pub(crate) clock: i64,
}

impl Counters {
    /// The names are the English ones, in every language of Windows.
    pub(crate) fn open(names: &[&str]) -> Result<Self, Why> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: without a name it reads this PC. Windows writes one handle.
        check(unsafe { OPEN.get()?(PCWSTR::null(), 0, &mut query) })?;
        // SAFETY: it was opened just now.
        let query = unsafe { PdhQuery::own(query) };
        let add = ADD.get()?;
        let counter = |name: &&str| {
            let name = wide(name);
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: the query is open, the name ends with a zero, and Windows writes one handle.
            check(unsafe { add(query.raw(), PCWSTR(name.as_ptr()), 0, &mut counter) })?;
            Ok(counter)
        };
        Ok(Self {
            counters: names.iter().map(counter).collect::<Result<_, Why>>()?,
            query,
            room: Vec::new(),
        })
    }

    /// Reads all of them. After this, they can be asked.
    pub(crate) fn read(&self) -> Result<(), Why> {
        // SAFETY: the query is open.
        check(unsafe { COLLECT.get()?(self.query.raw()) })
    }

    /// The value of a counter that counts only one thing. Many counters compare two readings, and
    /// after the first one they are `NotSampledYet`.
    pub(crate) fn number(&self, counter: usize) -> Result<f64, Why> {
        let counter = self.counter(counter)?;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NO_LIMIT.0);
        // SAFETY: the counter lives as long as the query. Windows writes one structure, and does
        // not need to say what type the counter has.
        check(unsafe { FORMAT.get()?(counter, format, std::ptr::null_mut(), &mut value) })?;
        if !is_valid(value.CStatus) {
            check(value.CStatus)?;
        }
        // SAFETY: this format was asked for.
        let number = unsafe { value.Anonymous.doubleValue };
        Ok(number)
    }

    /// The value for each thing that the counter counts, without any calculation.
    pub(crate) fn instances(&mut self, counter: usize) -> Result<Vec<Instance>, Why> {
        const WORD: usize = size_of::<u64>();
        let counter = self.counter(counter)?;
        let list = LIST.get()?;
        for _ in 0..4 {
            let mut size = u32::try_from(self.room.len().saturating_mul(WORD))
                .map_err(|_| Why::SourceFailed)?;
            let mut count = 0;
            // Windows takes every other address for a real one, also if there is no room behind it.
            let first = if self.room.is_empty() {
                std::ptr::null_mut()
            } else {
                self.room.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>()
            };
            // SAFETY: the counter lives as long as the query. Windows writes no more than `size`
            // bytes, and the room begins at an address that 8 divides.
            let status = unsafe { list(counter, &mut size, &mut count, first) };
            if status == PDH_MORE_DATA {
                // Some more room, because the next list can be longer.
                let words = (size as usize).div_ceil(WORD);
                self.room = vec![0; words.saturating_add(words.div_euclid(4))];
                continue;
            }
            check(status)?;
            if first.is_null() {
                return Ok(Vec::new());
            }
            let count = count as usize;
            if count.saturating_mul(size_of::<PDH_RAW_COUNTER_ITEM_W>())
                > self.room.len().saturating_mul(WORD)
            {
                return Err(Why::SourceFailed);
            }
            // SAFETY: the room begins with this many entries. Nobody writes into it meanwhile.
            let items = unsafe { slice::from_raw_parts(first, count) };
            let valid = items.iter().filter(|item| is_valid(item.RawValue.CStatus));
            let instance = |item: &PDH_RAW_COUNTER_ITEM_W| Instance {
                // SAFETY: the name is in the room too, and ends with a zero.
                name: text(unsafe { item.szName.as_wide() }),
                value: item.RawValue.FirstValue,
                clock: item.RawValue.SecondValue,
            };
            return Ok(valid.map(instance).collect());
        }
        Err(Why::SourceFailed)
    }

    fn counter(&self, number: usize) -> Result<PDH_HCOUNTER, Why> {
        self.counters.get(number).copied().ok_or(Why::SourceFailed)
    }
}

fn is_valid(status: u32) -> bool {
    [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA].contains(&status)
}

/// The numbers of the performance counters are not those of the rest of Windows.
fn check(status: u32) -> Result<(), Why> {
    match status {
        // After the first of two readings, or when a counter begins again.
        PDH_INVALID_DATA
        | PDH_CSTATUS_INVALID_DATA
        | PDH_CALC_NEGATIVE_DENOMINATOR
        | PDH_CALC_NEGATIVE_TIMEBASE
        | PDH_CALC_NEGATIVE_VALUE => return Err(Why::NotSampledYet),
        _ => {}
    }
    WIN32_ERROR(status).or_why().map_err(|why| match status {
        PDH_ACCESS_DENIED => Why::AccessDenied,
        // This PC has nothing that could be counted.
        PDH_CSTATUS_NO_OBJECT | PDH_CSTATUS_NO_COUNTER | PDH_CSTATUS_NO_INSTANCE | PDH_NO_DATA => {
            Why::NotSupported
        }
        _ => why,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_that_compares_needs_two_readings() {
        let names = [
            r"\Memory\Available Bytes",
            r"\Processor Information(_Total)\% Processor Utility",
            r"\Process(*)\Handle Count",
        ];
        let mut counters = Counters::open(&names).unwrap();
        counters.read().unwrap();
        assert!(counters.number(0).unwrap() > 0.);
        assert_eq!(counters.number(1), Err(Why::NotSampledYet));
        std::thread::sleep(std::time::Duration::from_millis(50));
        counters.read().unwrap();
        assert!(counters.number(1).unwrap() >= 0.);
        let processes = counters.instances(2).unwrap();
        assert!(
            processes
                .iter()
                .any(|it| it.name == "System" && it.value > 0)
        );
        assert_eq!(counters.number(3), Err(Why::SourceFailed));
        // Between two readings the list can grow.
        for words in [1, 5, 64] {
            counters.room = vec![0; words];
            assert_eq!(counters.instances(2).unwrap(), processes);
        }
    }

    #[test]
    fn a_counter_that_does_not_exist_is_not_supported() {
        let counters = Counters::open(&[r"\Tasklumen\Nothing"]);
        assert_eq!(counters.err(), Some(Why::NotSupported));
    }
}
