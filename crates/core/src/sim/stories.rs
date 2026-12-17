//! What happens on the simulated PC.

use super::{
    pc::Pc,
    scenario::{Scenario, app, disk, pc},
};
use crate::rules::VariantId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Story {
    /// Nothing special.
    Calm,
    /// One app takes most of the processor.
    CpuHog,
    /// One app takes most of the memory.
    MemoryPressure,
    /// One app keeps the disk busy.
    DiskStorm,
    /// The optional service is not installed, so some columns are empty.
    NoService,
    /// New hardware that does not say how busy its graphics card is.
    NewPc,
}

impl Story {
    pub const ALL: &[Self] = &[
        Self::Calm,
        Self::CpuHog,
        Self::MemoryPressure,
        Self::DiskStorm,
        Self::NoService,
        Self::NewPc,
    ];

    /// The PC is calm for a few seconds first, so that one sees the sentence change.
    pub(super) fn scenario(self) -> Scenario {
        match self {
            Self::Calm => Scenario::on(Pc::desktop(), "an ordinary day"),
            Self::CpuHog => Scenario::on(Pc::desktop(), "a video is made in the background")
                .from(5, app("Lanternfish Video").takes_processor(0.82))
                .from(5, app("Lanternfish Video").reads_and_writes('D', 6.0, 9.0))
                .ends_with(VariantId::CpuNamed),
            Self::MemoryPressure => Scenario::on(Pc::laptop(), "a browser with too many tabs")
                .from(5, app("Northwind Browser").fills_memory_up_to_mib(540))
                .from(5, pc().pages(5200.0))
                .from(5, disk('C').is_busy(0.62, 1.4))
                .ends_with(VariantId::MemLowNamed),
            Self::DiskStorm => {
                Scenario::on(Pc::laptop().with_hard_disk(), "a backup of everything")
                    .from(5, app("Saltmarsh Backup").reads_and_writes('C', 52.0, 18.0))
                    .from(5, disk('C').is_busy(0.99, 46.0))
                    .ends_with(VariantId::DiskBusyNamed)
            }
            Self::NoService => Scenario::on(
                Pc::desktop().without_service(),
                "an ordinary day without the service",
            ),
            Self::NewPc => Scenario::on(
                Pc::laptop().with_silent_graphics(),
                "a PC with graphics that say nothing",
            ),
        }
    }
}
