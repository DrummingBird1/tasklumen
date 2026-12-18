//! The processes as apps, the way a person sees them.

use super::{AppKey, GpuUse, GroupId, NetRate, ProcId, Ratio, RwRate, Sig, Why};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ops::Deref, sync::Arc};

/// All groups, and a way to find one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Vec<AppGroup>", into = "Vec<AppGroup>")]
pub struct AppTable {
    groups: Vec<AppGroup>,
    index: HashMap<GroupId, u32>,
}

impl From<Vec<AppGroup>> for AppTable {
    fn from(groups: Vec<AppGroup>) -> Self {
        let index = (0..)
            .zip(&groups)
            .map(|(place, group)| (group.id, place))
            .collect();
        Self { groups, index }
    }
}

impl From<AppTable> for Vec<AppGroup> {
    fn from(table: AppTable) -> Self {
        table.groups
    }
}

impl Deref for AppTable {
    type Target = [AppGroup];

    fn deref(&self) -> &[AppGroup] {
        &self.groups
    }
}

impl AppTable {
    pub fn group(&self, id: GroupId) -> Option<&AppGroup> {
        self.groups.get(*self.index.get(&id)? as usize)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppGroup {
    pub id: GroupId,
    pub key: AppKey,
    pub kind: AppKind,
    pub section: Section,
    pub title: Title,
    pub publisher: Option<Arc<str>>,
    /// Whether the app may be offered for closing. Unknown means no.
    pub closable: Sig<bool>,
    /// Built from names only. The path, the package and the windows are not known yet.
    pub provisional: bool,
    /// The process that gives the group its name and icon. It is one of the members.
    pub lead: ProcId,
    pub members: Vec<ProcId>,
    /// Titles of its windows. Only for the screen: they can hold private text.
    pub windows: Vec<Arc<str>>,
    pub sum: GroupSum,
}

/// What a group was recognised by. The numbers are stored in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppKind {
    App = 0,
    Packaged = 1,
    Service = 2,
    Windows = 3,
    /// Everything that has no row of its own in the history.
    Others = 4,
}

impl AppKind {
    pub fn from_number(number: u8) -> Option<Self> {
        [
            Self::App,
            Self::Packaged,
            Self::Service,
            Self::Windows,
            Self::Others,
        ]
        .into_iter()
        .find(|kind| *kind as u8 == number)
    }
}

/// The three parts of the process list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Section {
    /// It has a window.
    App,
    Windows,
    Background,
}

/// The name of a group. The text for the parts of Windows depends on the language, so it is made
/// where the language is known.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Title {
    Name(Arc<str>),
    /// A host with one service, by the name of the service for people.
    ServiceHost(Arc<str>),
    /// A host with this many services.
    SharedHost(u32),
    VirtualMachines,
}

/// The members of a group together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupSum {
    pub cpu: Sum<Ratio>,
    pub ws_private: u64,
    pub commit: u64,
    /// Bytes per second: the signal `proc.io`.
    pub io: Sum<f32>,
    pub disk: Sum<RwRate>,
    pub net: Sum<NetRate>,
    pub gpu: Sum<GpuUse>,
    pub threads: u32,
    pub handles: u32,
}

/// A sum over the members that have this value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sum<T> {
    pub value: Sig<T>,
    /// At least one member has no value, so the real sum may be higher.
    pub partial: bool,
}

impl<T> Sum<T> {
    /// Adds up the values that there are. Without any, the sum is missing too, for the reason that
    /// tells the user most.
    pub fn of(parts: impl IntoIterator<Item = Sig<T>>, add: impl Fn(T, T) -> T) -> Self {
        let mut sum = None;
        let mut missing: Option<Why> = None;
        for part in parts {
            match part {
                Sig::Value(value) => {
                    sum = Some(match sum {
                        Some(before) => add(before, value),
                        None => value,
                    });
                }
                Sig::Unavailable(why) => {
                    missing = Some(missing.map_or(why, |before| before.more_useful(why)));
                }
            }
        }
        Self {
            partial: sum.is_some() && missing.is_some(),
            value: Sig::from_option(sum, missing.unwrap_or(Why::NotSampledYet)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_never_hides_that_something_is_missing() {
        let add = |a, b| a + b;
        let value = Sig::Value;
        let denied = Sig::Unavailable(Why::AccessDenied);
        let service = Sig::Unavailable(Why::NeedsService);
        let full = Sum::of([value(1), value(2)], add);
        assert_eq!((full.value, full.partial), (value(3), false));
        let partial = Sum::of([value(1), denied], add);
        assert_eq!((partial.value, partial.partial), (value(1), true));
        let nothing = Sum::of([denied, service, denied], add);
        assert_eq!((nothing.value, nothing.partial), (service, false));
    }

    #[test]
    fn the_numbers_in_the_history_lead_back_to_the_kind() {
        for number in 0..=4 {
            assert_eq!(AppKind::from_number(number).unwrap() as u8, number);
        }
        assert_eq!(AppKind::from_number(5), None);
    }
}
