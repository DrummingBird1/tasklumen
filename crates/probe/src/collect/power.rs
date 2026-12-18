//! Battery, and the speed that the power management allows.
//!
//! The power mode is not in here, because nobody can ask for it: Windows reports it to
//! [`crate::notify`].

use super::{Collect, Entry};
use crate::{
    rounds::Turn,
    shared::{Change, Role},
    win,
};
use tasklumen_core::model::{
    Collector, PowerSource, Ratio, Row, Sig, SignalId, SignalSet, Why,
    raw::{RawProcessorPower, RawTick},
};
use windows::Win32::System::Power::{PROCESSOR_POWER_INFORMATION, SYSTEM_POWER_STATUS};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Power,
    role: Role::Device,
    rows: &[Row::Minute],
    signals: SignalSet::of(&[SignalId::PowerSource]),
    changes: &[Change::Power],
    early: false,
    on_bell: false,
    make: &|| Box::new(Power),
};

struct Power;

impl Collect for Power {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            power_source: turn.run(Collector::Power, source),
            ..RawTick::default()
        });
    }
}

fn source() -> Result<PowerSource, Why> {
    understand(&win::power::supply()?)
}

fn understand(status: &SYSTEM_POWER_STATUS) -> Result<PowerSource, Why> {
    const UNKNOWN: u8 = 255;
    const NO_BATTERY: u8 = 128;
    let battery = match status.BatteryFlag {
        UNKNOWN => return Err(Why::NotSupported),
        flags if flags & NO_BATTERY != 0 => None,
        _ => Some(match status.BatteryLifePercent {
            UNKNOWN => Sig::Unavailable(Why::SourceFailed),
            percent => Ratio::of(percent.into(), 100.),
        }),
    };
    Ok(PowerSource {
        // A PC that does not know it is plugged in.
        on_ac: status.ACLineStatus != 0,
        battery,
    })
}

/// For [`super::thermal`], which reads everything that limits the speed. It calls this as
/// [`Collector::Limits`].
pub(crate) fn processors() -> Result<Vec<RawProcessorPower>, Why> {
    let power = |one: &PROCESSOR_POWER_INFORMATION| RawProcessorPower {
        max_mhz: one.MaxMhz,
        limit_mhz: one.MhzLimit,
        current_mhz: one.CurrentMhz,
    };
    Ok(win::power::processors()?.iter().map(power).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pc_without_a_battery_is_not_one_with_an_empty_battery() {
        let status = |ac, flag, percent| {
            understand(&SYSTEM_POWER_STATUS {
                ACLineStatus: ac,
                BatteryFlag: flag,
                BatteryLifePercent: percent,
                ..Default::default()
            })
        };
        let desktop = status(1, 128, 255).unwrap();
        assert!(desktop.on_ac && desktop.battery.is_none());
        let laptop = status(0, 4, 3).unwrap();
        assert!(!laptop.on_ac);
        assert_eq!(laptop.battery, Some(Ratio::of(3., 100.)));
        assert_eq!(status(1, 255, 255), Err(Why::NotSupported));
        let unknown = status(0, 0, 255).unwrap();
        let level = Some(Sig::Unavailable(Why::SourceFailed));
        assert_eq!((unknown.on_ac, unknown.battery), (false, level));
    }

    #[test]
    fn the_processors_of_this_pc_have_a_speed() {
        let all = processors().unwrap();
        assert!(!all.is_empty());
        assert!(
            all.iter().all(|one| one.limit_mhz <= one.max_mhz),
            "{all:?}"
        );
    }
}
