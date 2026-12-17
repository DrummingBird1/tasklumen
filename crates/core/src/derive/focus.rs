//! The app that the user works with.
//!
//! Whoever looks at Tasklumen or at the start menu still means the app from before. So that one
//! stays for a while, together with the time at which it was last seen in front.

use super::{
    Facts,
    held::{Held, Moment, Waiting},
    processes::Running,
};
use crate::{
    group::paths::{is_inside, same_name},
    model::{
        FocusApp, GroupId, Identity, Mono, ProcId, Row,
        raw::{RawFront, RawTick},
    },
};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// After this long, nobody can say what the user still means.
const KEPT: Duration = Duration::from_secs(600);

/// Parts of Windows that come in front of the app without taking its place: the lock screen, the
/// question for administrator rights, the start menu, search, notifications, the keyboard on the
/// screen, and the frame around a packaged app.
const HELPERS: [&str; 12] = [
    "lockapp.exe",
    "logonui.exe",
    "consent.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "searchui.exe",
    "textinputhost.exe",
    "applicationframehost.exe",
    "screenclippinghost.exe",
];

#[derive(Debug)]
pub(super) struct Focus {
    new: Waiting<RawFront>,
    /// Only for the age of the newest reading, and for whether it failed.
    read: Held<()>,
    last: Option<Front>,
}

#[derive(Clone, Copy, Debug)]
struct Front {
    id: ProcId,
    last_front: Mono,
    in_front: bool,
}

/// What has to be known to tell an app from a part of Windows.
pub(super) struct Who<'a, G> {
    pub(super) facts: &'a Facts,
    pub(super) running: &'a Running,
    pub(super) identities: &'a HashMap<ProcId, Arc<Identity>>,
    pub(super) group_of: G,
}

impl Focus {
    pub(super) fn new() -> Self {
        Self {
            new: Waiting::default(),
            read: Held::new(Row::Windows),
            last: None,
        }
    }

    pub(super) fn take<G>(&mut self, raw: &RawTick, who: &Who<'_, G>, moment: Moment<'_>)
    where
        G: Fn(ProcId) -> Option<GroupId>,
    {
        let Some(reading) = self.new.next(&raw.front, who.running.read()) else {
            return;
        };
        let at = reading.at;
        self.read.keep(at, reading.data.map(|_| ()));
        let RawFront { pid, below } = reading.data.unwrap_or_default();
        let app = |pid| who.app(who.running.owner(pid, at, moment)?);
        if let Some(id) = pid.and_then(app) {
            self.last = Some(Front {
                id,
                last_front: at,
                in_front: true,
            });
        } else if let Some(last) = &mut self.last {
            last.in_front = false;
        } else if let Some(id) = below.and_then(app) {
            // Tasklumen was started over an app that nobody has seen in front.
            self.last = Some(Front {
                id,
                last_front: at,
                in_front: false,
            });
        }
    }

    pub(super) fn app<G>(&self, who: &Who<'_, G>, moment: Moment<'_>) -> Option<FocusApp>
    where
        G: Fn(ProcId) -> Option<GroupId>,
    {
        let last = self.last?;
        if !who.running.contains(last.id) || moment.now.since(last.last_front) > KEPT {
            return None;
        }
        Some(FocusApp {
            proc: last.id,
            group: (who.group_of)(last.id)?,
            last_front: last.last_front,
            in_front: last.in_front && self.read.current(moment).value().is_some(),
        })
    }
}

impl<G> Who<'_, G>
where
    G: Fn(ProcId) -> Option<GroupId>,
{
    /// `None` for Tasklumen itself and for what only covers an app.
    fn app(&self, id: ProcId) -> Option<ProcId> {
        let is_own = id == self.facts.own
            || (self.group_of)(id)
                .is_some_and(|group| (self.group_of)(self.facts.own) == Some(group));
        let name = self.running.name(id)?;
        let is_helper = HELPERS.iter().any(|helper| same_name(name, helper)) && {
            // Anybody can give a program such a name.
            let path = self
                .identities
                .get(&id)
                .and_then(|identity| identity.path.as_deref());
            path.is_none_or(|path| is_inside(path, &self.facts.system_root))
        };
        (!is_own && !is_helper).then_some(id)
    }
}
