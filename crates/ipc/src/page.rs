//! A place in the window of Tasklumen: a page, its order and one selected row.
//!
//! It holds only numbers and the names of columns, so nobody can put text of their own on the
//! screen with it.

use crate::bounded::Word;
use crate::ids::ProcId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRef {
    pub page: Page,
    /// The stable name of a column, such as `CpuTime`. One that the app does not know is ignored.
    pub sort: Option<Word<24>>,
    pub select: Option<RowRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Page {
    /// The sentence that says what slows the PC down.
    Now,
    Processes,
    Performance(PerfView),
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
    MemoryMap,
    Ports,
}

/// The device whose page is open. The numbers are those of the running app; one that it does not
/// know leads to the first device of that kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PerfView {
    Cpu,
    Memory,
    Disk { number: u32, generation: u32 },
    Nic(u64),
    Gpu(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowRef {
    /// The number of an app group. It is valid until the app ends.
    App(u32),
    Process(ProcId),
}
