//! The columns of the process pages.

use super::Row;
use serde::{Deserialize, Serialize};

macro_rules! columns {
    (@row) => { None };
    (@row $row:ident) => { Some(Row::$row) };
    ($($(#[$doc:meta])* $id:ident $(: $row:ident)?,)*) => {
        /// One column of the pages "Processes" and "Details".
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum Column {
            $($(#[$doc])* $id,)*
        }

        impl Column {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            /// What has to be read for this column besides the list of processes.
            pub fn row(self) -> Option<Row> {
                match self {
                    $(Self::$id => columns!(@row $($row)?),)*
                }
            }
        }
    };
}

columns! {
    Name,
    /// Suspended, not responding, efficiency mode.
    Status: Columns,
    /// App, background process or Windows process.
    Type,
    Publisher: Columns,
    Description: Columns,
    Pid,
    /// The name of the program file.
    ProcessName,
    Path: Columns,
    CommandLine: Columns,
    User: Columns,
    Session,
    Job,

    Cpu,
    CpuTime,
    Cycles,
    /// As Windows 11 shows it. It can be above 100 %.
    CpuUtility: PagePdh,
    BasePriority,
    Threads,
    Handles,

    /// The memory that only this process uses.
    Memory,
    WorkingSet,
    WorkingSetPeak,
    WorkingSetDelta,
    WorkingSetShared,
    Commit,
    PagedPool,
    NonpagedPool,
    PageFaults,
    PageFaultsDelta,

    /// Bytes that really went to or came from a disk.
    Disk: Service,
    Network: Service,
    Gpu: GpuProcess,
    GpuEngine: GpuProcess,
    GpuDedicated: GpuProcessMemory,
    GpuShared: GpuProcessMemory,
    /// An estimate from the load.
    PowerUsage,
    PowerTrend,

    IoReads,
    IoWrites,
    IoOther,
    IoReadBytes,
    IoWriteBytes,
    IoOtherBytes,

    UserObjects: Columns,
    GdiObjects: Columns,
    Elevated: Columns,
    UacVirtualization: Columns,
    Architecture: Columns,
    OsContext: Columns,
    DpiAwareness: Columns,
    PowerThrottling: Columns,
    /// Data execution prevention.
    Dep: Columns,
    /// Control flow guard.
    Cfg: Columns,
    /// Stack protection by the processor.
    ShadowStack: Columns,
}

/// A set of columns, for example those on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ColumnSet(u64);

impl ColumnSet {
    pub const EMPTY: Self = Self(0);

    pub const fn of(columns: &[Column]) -> Self {
        let mut set = Self::EMPTY;
        let mut place = 0;
        while place < columns.len() {
            set = set.with(columns[place]);
            place += 1;
        }
        set
    }

    pub const fn with(self, column: Column) -> Self {
        Self(self.0 | 1 << column as u32)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, column: Column) -> bool {
        self.0 & (1 << column as u32) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Column> {
        Column::ALL
            .iter()
            .copied()
            .filter(move |column| self.contains(*column))
    }
}

impl FromIterator<Column> for ColumnSet {
    fn from_iter<I: IntoIterator<Item = Column>>(columns: I) -> Self {
        columns.into_iter().fold(Self::EMPTY, Self::with)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_column_fits_into_a_set() {
        assert!(Column::ALL.len() <= u64::BITS as usize);
        let all = ColumnSet::of(Column::ALL);
        assert!(all.iter().eq(Column::ALL.iter().copied()));
        assert_eq!(all, Column::ALL.iter().copied().collect());
    }
}
