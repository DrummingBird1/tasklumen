//! What is measured in a bucket: the columns of the whole PC and those of an app.

use crate::history::{Metric, Resource};
use std::fmt;

/// A value that can be missing, in the four bytes of the value alone. A month in memory has
/// millions of them.
#[derive(Clone, Copy)]
pub struct Opt(f32);

impl Opt {
    pub const MISSING: Self = Self(f32::NAN);

    pub fn get(self) -> Option<f32> {
        (!self.0.is_nan()).then_some(self.0)
    }
}

impl From<Option<f32>> for Opt {
    fn from(value: Option<f32>) -> Self {
        value
            .filter(|value| value.is_finite())
            .map_or(Self::MISSING, Self)
    }
}

impl PartialEq for Opt {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl fmt::Debug for Opt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}

/// How two values of the same time become one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// By the time in which each was measured.
    Mean,
    /// By the transfers of each. Ten slow ones do not count like ten thousand fast ones.
    PerTransfer,
    Highest,
    Newest,
    Total,
}

/// A file keeps whole numbers of these units. In memory the units are those of [`Metric`].
#[derive(Clone, Copy, Debug)]
enum Unit {
    /// A hundredth of a percent of a whole.
    Share,
    /// The same, added up over parts of a graphics card that work side by side. It can be more than
    /// the whole.
    Shares,
    /// The same, for a value that ends at 1.25.
    Strain,
    Kib,
    Mib,
    /// The values are milliseconds.
    Microsecond,
    One,
}

impl Unit {
    fn size(self) -> f64 {
        match self {
            Self::Share | Self::Shares | Self::Strain => 0.0001,
            Self::Kib => 1024.,
            Self::Mib => 1024. * 1024.,
            Self::Microsecond => 0.001,
            Self::One => 1.,
        }
    }

    /// A file with a higher number is damaged.
    fn highest(self) -> i64 {
        match self {
            Self::Share => 10_000,
            Self::Strain => 12_500,
            Self::Shares | Self::Kib | Self::Mib | Self::Microsecond | Self::One => 1 << 40,
        }
    }
}

macro_rules! columns {
    ($(#[$outer:meta])* $kind:ident {
        $($(#[$doc:meta])* $id:ident $name:literal $join:ident $unit:ident,)*
    }) => {
        $(#[$outer])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $kind {
            $($(#[$doc])* $id,)*
        }

        impl $kind {
            pub const ALL: &[Self] = &[$(Self::$id),*];
            pub const COUNT: usize = Self::ALL.len();

            /// Its name in a file.
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),* }
            }

            pub fn join(self) -> Join {
                match self { $(Self::$id => Join::$join),* }
            }

            fn unit(self) -> Unit {
                match self { $(Self::$id => Unit::$unit),* }
            }

            /// The whole number for a file.
            pub fn to_number(self, value: f32) -> i64 {
                let unit = self.unit();
                let number = (f64::from(value) / unit.size()).round() as i64;
                number.clamp(0, unit.highest())
            }

            /// `None` if this column cannot have such a number, so the file is damaged.
            pub fn value_of(self, number: i64) -> Option<f32> {
                let unit = self.unit();
                let is_possible = (0..=unit.highest()).contains(&number);
                is_possible.then(|| (number as f64 * unit.size()) as f32)
            }
        }
    };
}

columns! {
    /// The values of the whole PC.
    Column {
        Cpu "cpu" Mean Share,
        CpuMax "cpu_max" Highest Share,
        CpuLow "cpu_low" Mean Share,
        /// Interrupts and deferred procedure calls.
        CpuDpc "cpu_dpc" Mean Share,
        CpuLimit "cpu_limit" Mean Share,
        MemAvail "mem_avail" Mean Mib,
        Commit "commit_mb" Mean Mib,
        CommitLimit "commit_lim" Mean Mib,
        Paging "paging" Mean Share,
        PagingMax "paging_max" Highest Share,
        DiskBusy "disk_busy" Mean Share,
        DiskBusyMax "disk_busy_max" Highest Share,
        /// Without a transfer there is no value.
        DiskLatency "disk_us" PerTransfer Microsecond,
        /// Also that of a transfer which did not complete.
        DiskLatencyMax "disk_us_max" Highest Microsecond,
        /// Of the busiest disk, like the latency.
        DiskOps "disk_ops" Mean One,
        /// How close a disk came to what the rules would report. 1 is the limit. The other columns
        /// do not say it, because the busiest disk is not always one that the PC needs.
        DiskStrain "disk_strain" Mean Strain,
        DiskRead "disk_r" Mean Kib,
        DiskWrite "disk_w" Mean Kib,
        Gpu "gpu" Mean Share,
        GpuMax "gpu_max" Highest Share,
        GpuMemory "gpu_mem" Mean Mib,
        NetReceive "net_rx" Mean Kib,
        NetSend "net_tx" Mean Kib,
        /// While nothing was sent there is no value.
        Resent "net_retx" Mean Share,
        /// Bit 0: on battery. Bit 1: the battery saver. From bit 2 on: the number of the power mode
        /// plus 1, or 0 if it is not known.
        Power "power" Newest One,
        /// Processes that started and ended between two lists.
        Missed "missed" Total One,
    }
}

columns! {
    /// The values of an app.
    AppColumn {
        Cpu "cpu" Mean Share,
        CpuMax "cpu_max" Highest Share,
        Memory "mem" Mean Mib,
        Io "io" Mean Kib,
        Gpu "gpu" Mean Shares,
        Net "net" Mean Kib,
    }
}

impl Column {
    pub fn of(metric: Metric) -> Self {
        match metric {
            Metric::Cpu => Self::Cpu,
            Metric::CpuLow => Self::CpuLow,
            Metric::CpuLimit => Self::CpuLimit,
            Metric::MemAvailable => Self::MemAvail,
            Metric::Commit => Self::Commit,
            Metric::Paging => Self::Paging,
            Metric::DiskBusy => Self::DiskBusy,
            Metric::DiskLatency => Self::DiskLatency,
            Metric::DiskStrain => Self::DiskStrain,
            Metric::DiskRead => Self::DiskRead,
            Metric::DiskWrite => Self::DiskWrite,
            Metric::Gpu => Self::Gpu,
            Metric::GpuMemory => Self::GpuMemory,
            Metric::NetReceive => Self::NetReceive,
            Metric::NetSend => Self::NetSend,
            Metric::Resent => Self::Resent,
        }
    }
}

impl AppColumn {
    pub fn of(resource: Resource) -> Self {
        match resource {
            Resource::Cpu => Self::Cpu,
            Resource::Memory => Self::Memory,
            Resource::Io => Self::Io,
            Resource::Gpu => Self::Gpu,
            Resource::Net => Self::Net,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gives_back_what_was_written_and_refuses_nonsense() {
        let there_and_back = |column: Column, value: f32| {
            let number = column.to_number(value);
            column.value_of(number).unwrap()
        };
        assert!((there_and_back(Column::Cpu, 0.1234) - 0.1234).abs() < 1e-6);
        assert_eq!(there_and_back(Column::DiskLatency, 12.5), 12.5);
        assert_eq!(there_and_back(Column::MemAvail, 8e9), 7_999_586_304.);
        // What goes into a file must also be accepted when it comes out.
        assert_eq!(there_and_back(Column::Cpu, 1.0001), 1.);
        assert_eq!(there_and_back(Column::DiskStrain, 1.25), 1.25);
        assert!(there_and_back(Column::NetReceive, f32::MAX) > 1e15);
        assert_eq!(Column::Cpu.value_of(10_001), None);
        assert_eq!(Column::DiskRead.value_of(-1), None);
        assert_eq!(AppColumn::Memory.value_of(i64::MAX), None);
    }

    #[test]
    fn the_names_of_the_columns_are_unique() {
        for (place, column) in Column::ALL.iter().enumerate() {
            assert_eq!(*column as usize, place);
            let same = Column::ALL.iter().filter(|one| one.name() == column.name());
            assert_eq!(same.count(), 1);
        }
    }
}
