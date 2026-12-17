//! How each device is doing, for the first line on its page.

use super::{Args, HeadId, Verdict};
use crate::model::PerfView;
use serde::{Deserialize, Serialize};

/// One device that has a reading now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub view: PerfView,
    /// `None`: no rule judges it now.
    pub standing: Option<Standing>,
    /// The first line on its page. The page adds only the name of the device.
    pub head: HeadId,
    pub args: Args,
}

impl Device {
    /// Whether these are exactly the values that the first line needs, each of the right kind.
    pub fn fits(&self) -> bool {
        self.args.are(self.head.args())
    }
}

/// A page may call a reading normal only if the rules see it in the same way. Otherwise the page of
/// the processor could say that all is well while the main sentence says the opposite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Standing {
    /// It has been inside the calm limits for a while, and past no line in its charts.
    Normal,
    /// It is above a calm limit, or little is left, but no rule reports it now.
    Busy,
    /// A rule reports it, also as an early result.
    Over,
}

impl Verdict {
    /// `None`: it has no reading now, or no rule judges it.
    pub fn standing(&self, view: PerfView) -> Option<Standing> {
        let mut devices = self.devices.iter();
        devices.find(|device| device.view == view)?.standing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{GpuId, NicId, Ratio},
        rules::{Arg, ArgName},
    };

    #[test]
    fn a_device_without_an_entry_has_no_standing() {
        let device = |view, standing, head| Device {
            view,
            standing,
            head,
            args: Args::default(),
        };
        let card = |number| PerfView::Gpu(GpuId(number));
        let adapter = PerfView::Nic(NicId(7));
        let verdict = Verdict {
            devices: vec![
                device(PerfView::Memory, Some(Standing::Over), HeadId::MemoryLow),
                device(card(1), Some(Standing::Normal), HeadId::GraphicsNormal),
                device(adapter, None, HeadId::Network),
            ],
            ..Verdict::checking()
        };
        assert_eq!(verdict.standing(PerfView::Memory), Some(Standing::Over));
        assert_eq!(verdict.standing(card(1)), Some(Standing::Normal));
        for view in [adapter, card(2), PerfView::Cpu] {
            assert_eq!(verdict.standing(view), None);
        }
    }

    #[test]
    fn the_first_line_takes_only_its_own_values() {
        let fits = |head, args| {
            let view = PerfView::Nic(NicId(7));
            let standing = None;
            Device {
                view,
                standing,
                head,
                args,
            }
            .fits()
        };
        let both = |down, up| Args::from([(ArgName::Down, down), (ArgName::Up, up)]);
        let bits = both(Arg::Bits(2e6), Arg::Bits(1e5));
        assert!(fits(HeadId::Network, bits.clone()));
        assert!(!fits(HeadId::NetworkLoss, bits));
        let lost = Args::from([(ArgName::Pct, Arg::Share(Ratio::FULL))]);
        assert!(fits(HeadId::NetworkLoss, lost));
        // Windows shows the speed of a network in bits, not in bytes.
        let bytes = both(Arg::Speed(2e6), Arg::Speed(1e5));
        assert!(!fits(HeadId::Network, bytes));
    }
}
