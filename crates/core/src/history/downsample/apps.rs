//! What each app used, added up from its groups and its processes.

use super::part::App;
use crate::{
    history::Resource,
    model::{AppGroup, AppKey, AppTable, GroupId, NetRate, ProcId, ProcSnapshot, Ticks, Title},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

/// The apps that were seen since the program started. Their numbers are shorter than their keys.
#[derive(Clone, Debug, Default)]
pub(super) struct Apps {
    numbers: HashMap<AppKey, u32>,
    list: Vec<Known>,
    /// The user does not want to have these in the history.
    left_out: BTreeSet<AppKey>,
}

#[derive(Clone, Debug)]
struct Known {
    app: Arc<App>,
    /// Its name was only the name of a file, because nothing better was known yet.
    provisional: bool,
}

/// What an app used in the time of one reading. Two groups of the same app are one here.
#[derive(Clone, Debug, Default)]
pub(super) struct Usage {
    /// `false`: it is recorded only in the sum of all others.
    pub(super) own: bool,
    /// In the order of [`Resource::ALL`].
    pub(super) values: [Option<f32>; Resource::ALL.len()],
    pub(super) net: Option<NetRate>,
}

impl Apps {
    pub(super) fn get(&self, number: u32) -> Option<&Arc<App>> {
        self.list.get(number as usize).map(|known| &known.app)
    }

    /// Knows no app any more, but still the list of those that are left out.
    pub(super) fn forget_all(&mut self) -> Self {
        Self {
            left_out: std::mem::take(&mut self.left_out),
            ..Self::default()
        }
    }

    pub(super) fn is_left_out(&self, key: &AppKey) -> bool {
        self.left_out.contains(key)
    }

    /// Replaces the list of apps that are recorded only in the sum of all others. Gives the numbers
    /// of those on it.
    pub(super) fn leave_out(&mut self, keys: BTreeSet<AppKey>) -> Vec<u32> {
        self.left_out = keys;
        let numbers = self.left_out.iter().filter_map(|key| self.numbers.get(key));
        numbers.copied().collect()
    }

    fn number(&mut self, group: &AppGroup) -> u32 {
        let known = |group: &AppGroup| Known {
            app: Arc::new(App {
                key: group.key.clone(),
                name: name_of(&group.title, &group.key),
                publisher: group.publisher.clone(),
                kind: group.kind,
            }),
            provisional: group.provisional,
        };
        if let Some(number) = self.numbers.get(&group.key) {
            let before = &mut self.list[*number as usize];
            if before.provisional && !group.provisional {
                *before = known(group);
            }
            return *number;
        }
        let number = self.list.len() as u32;
        self.list.push(known(group));
        self.numbers.insert(group.key.clone(), number);
        number
    }

    /// What every app uses at the moment, by its number, and the number of the app of each group.
    pub(super) fn usage(
        &mut self,
        table: &AppTable,
    ) -> (BTreeMap<u32, Usage>, HashMap<GroupId, u32>) {
        let mut usage: BTreeMap<u32, Usage> = BTreeMap::new();
        let mut groups = HashMap::new();
        for group in table.iter() {
            let number = self.number(group);
            groups.insert(group.id, number);
            let app = usage.entry(number).or_default();
            // What is known only by the name of its file can turn out to be another app.
            app.own |= !group.provisional && !self.is_left_out(&group.key);
            let sum = &group.sum;
            let values = [
                sum.cpu.value.value().map(|cpu| cpu.get()),
                Some(sum.ws_private as f32),
                sum.io.value.value().copied(),
                sum.gpu.value.value().map(|gpu| gpu.load.get()),
                sum.net.value.value().map(|net| net.total()),
            ];
            for (both, value) in app.values.iter_mut().zip(values) {
                if let Some(value) = value {
                    *both = Some(both.unwrap_or(0.) + value);
                }
            }
            if let Some(net) = sum.net.value.value() {
                let both = app.net.get_or_insert(NetRate { rx: 0., tx: 0. });
                both.rx += net.rx;
                both.tx += net.tx;
            }
        }
        (usage, groups)
    }
}

/// The name of an app in the history. For the parts of Windows that only the language of the user
/// can name, it is the last part of the key, such as `netsvcs`.
pub(super) fn name_of(title: &Title, key: &AppKey) -> Arc<str> {
    match title {
        Title::Name(name) | Title::ServiceHost(name) => name.clone(),
        Title::SharedHost(_) | Title::VirtualMachines => {
            let key = key.as_str();
            key.rsplit(['/', ':']).next().unwrap_or(key).into()
        }
    }
}

/// The counters of all processes at the last reading.
#[derive(Clone, Debug, Default)]
pub(super) struct Counters(Option<HashMap<ProcId, Counter>>);

#[derive(Clone, Copy, Debug)]
struct Counter {
    cpu: Ticks,
    io: u64,
}

impl Counters {
    /// What the processes did until now belongs to nobody, because it was not recorded.
    pub(super) fn forget(&mut self) {
        self.0 = None;
    }

    /// The processor time and the bytes that each process used since the last reading. One that was
    /// not there before counts with everything it did. One that has ended in the meantime is
    /// missing: its last part is not known.
    pub(super) fn used(&mut self, procs: &ProcSnapshot) -> Vec<(GroupId, Ticks, u64)> {
        let now: HashMap<_, _> = procs
            .rows
            .iter()
            .map(|row| {
                let cpu = row.cpu_time;
                let io = row.io.read.saturating_add(row.io.write);
                (row.id, Counter { cpu, io })
            })
            .collect();
        let used = self.0.as_ref().map_or_else(Vec::new, |before| {
            let used = procs.rows.iter().filter_map(|row| {
                let now = now.get(&row.id)?;
                let (cpu, io) = match before.get(&row.id) {
                    Some(before) => (
                        now.cpu.0.saturating_sub(before.cpu.0),
                        now.io.saturating_sub(before.io),
                    ),
                    None => (now.cpu.0, now.io),
                };
                (cpu > 0 || io > 0).then_some((row.group, Ticks(cpu), io))
            });
            used.collect()
        });
        self.0 = Some(now);
        used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_windows_get_a_name_from_their_key() {
        let netsvcs = AppKey::of_host_group("netsvcs");
        assert_eq!(&*name_of(&Title::SharedHost(12), &netsvcs), "netsvcs");
        let machine = AppKey::of_program(None, "vmmemWSL");
        assert_eq!(&*name_of(&Title::VirtualMachines, &machine), "vmmemwsl");
        let audio = Title::ServiceHost("Windows Audio".into());
        assert_eq!(&*name_of(&audio, &netsvcs), "Windows Audio");
    }
}
