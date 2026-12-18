//! The windows of all apps, and those that do not react.

use super::{
    held::{Held, Moment, Shared, Waiting},
    processes::Running,
};
use crate::model::{
    FocusApp, GroupId, HungWindow, Mono, ProcId, Row, Sec, Sig, TopWindow, WindowSample,
    raw::{RawTick, RawTopWindow, RawWindows},
};

#[derive(Debug)]
pub(super) struct Windows {
    new: Waiting<RawWindows>,
    named: Held<Named>,
    /// Those of the newest good reading.
    hung: Vec<Hung>,
    sample: Shared<WindowSample>,
}

/// Windows whose processes are known. The one in front comes first.
#[derive(Debug)]
struct Named {
    tops: Vec<(ProcId, RawTopWindow)>,
    hung: Vec<Hung>,
}

#[derive(Clone, Copy, Debug)]
struct Hung {
    hwnd: isize,
    id: ProcId,
    since: Mono,
    debugged: Sig<bool>,
    minimized: bool,
}

impl Windows {
    pub(super) fn new() -> Self {
        Self {
            new: Waiting::default(),
            named: Held::new(Row::Windows),
            hung: Vec::new(),
            sample: Shared::default(),
        }
    }

    /// Nobody waited for a window while the PC slept.
    pub(super) fn slept(&mut self) {
        self.hung.clear();
    }

    pub(super) fn take(&mut self, raw: &RawTick, running: &Running, moment: Moment<'_>) {
        let Some(reading) = self.new.next(&raw.windows, running.read()) else {
            return;
        };
        let at = reading.at;
        let owner = |pid| running.owner(pid, at, moment);
        let named = reading.data.map(|windows| {
            let mut hung = Vec::new();
            for window in windows.hung {
                let Some(id) = owner(window.pid) else {
                    continue;
                };
                // The number of a closed window can come back at another process.
                let is_same = |old: &&Hung| (old.hwnd, old.id) == (window.hwnd, id);
                hung.push(Hung {
                    hwnd: window.hwnd,
                    id,
                    since: self.hung.iter().find(is_same).map_or(at, |old| old.since),
                    debugged: window.debugged,
                    minimized: window.minimized,
                });
            }
            hung.sort_by_key(|window| (window.id, window.hwnd));
            self.hung.clone_from(&hung);
            let tops = windows.tops.into_iter();
            Named {
                tops: tops
                    .filter_map(|top| Some((owner(top.pid)?, top)))
                    .collect(),
                hung,
            }
        });
        self.named.keep(at, named);
    }

    /// The windows with the time at which they were read.
    pub(super) fn tops(&self, moment: Moment<'_>) -> Sig<(Mono, &[(ProcId, RawTopWindow)])> {
        let read = self.named.at().unwrap_or(moment.now);
        self.named
            .current(moment)
            .map(|named| (read, &named.tops[..]))
    }

    pub(super) fn is_hung(&self, moment: Moment<'_>, id: ProcId) -> bool {
        let named = self.named.current(moment);
        named
            .value()
            .is_some_and(|named| named.hung.iter().any(|window| window.id == id))
    }

    pub(super) fn section(
        &mut self,
        moment: Moment<'_>,
        running: &Running,
        group_of: impl Fn(ProcId) -> Option<GroupId>,
        focus: Option<FocusApp>,
    ) -> Sec<WindowSample> {
        let sample = self.named.current(moment).map(|named| {
            let tops = named.tops.iter().filter(|(id, _)| running.contains(*id));
            let hung = named
                .hung
                .iter()
                .filter(|window| running.contains(window.id));
            WindowSample {
                tops: tops
                    .map(|(id, top)| TopWindow {
                        hwnd: top.hwnd,
                        id: *id,
                        title: top.title.clone(),
                        flags: top.flags,
                    })
                    .collect(),
                hung: hung
                    .filter_map(|window| {
                        Some(HungWindow {
                            id: window.id,
                            group: group_of(window.id)?,
                            since: window.since,
                            debugged: window.debugged,
                            minimized: window.minimized,
                        })
                    })
                    .collect(),
                focus,
            }
        });
        let at = self.named.at().unwrap_or(moment.now);
        self.sample.section(at, sample)
    }
}
