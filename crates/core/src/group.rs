//! Puts processes together into apps, the way a person sees them.
//!
//! A process keeps its group as long as it runs. So the work for each snapshot is small, and no row
//! jumps to another place.

mod faces;
pub(crate) mod paths;
mod rules;
mod table;

#[cfg(test)]
mod tests;

use crate::{
    derive::{Facts, Hosts},
    model::{
        GroupId, Identity, Mono, ProcId, ProcRow, SecurityList, ServiceRow, Sig, raw::RawTopWindow,
    },
};
use faces::Face;
use rules::{Bond, Decision, Rules};
use std::{
    collections::{BTreeMap, HashMap, btree_map::Entry},
    sync::Arc,
};
use table::{Presence, Source};

/// What is known about the processes at the moment. Anything but the list itself can still be
/// missing; then the groups are provisional.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    /// When the list was read.
    pub at: Mono,
    /// The oldest first. Their groups are not looked at.
    pub procs: &'a [ProcRow],
    /// Those that ended since the list before.
    pub ended: &'a [ProcId],
    pub identities: &'a HashMap<ProcId, Arc<Identity>>,
    /// With the time at which they were read. Only `NotSampledYet` makes the groups wait for them.
    pub services: Sig<(Mono, &'a [ServiceRow])>,
    /// The same for the windows. The one in front comes first.
    pub windows: Sig<(Mono, &'a [(ProcId, RawTopWindow)])>,
    pub security: Option<&'a SecurityList>,
}

impl<'a> Known<'a> {
    fn row(&self, id: ProcId) -> Option<&'a ProcRow> {
        let place = self
            .procs
            .binary_search_by_key(&by_age(&id), |row| by_age(&row.id));
        Some(&self.procs[place.ok()?])
    }

    fn hosts(&self) -> Hosts<'a> {
        Hosts::of(self.services.value().map_or(&[], |(_, services)| *services))
    }
}

#[derive(Debug)]
pub struct Grouper {
    facts: Facts,
    members: HashMap<ProcId, Member>,
    groups: BTreeMap<GroupId, Group>,
    bonds: HashMap<Bond, GroupId>,
    /// The newest one. No number is used twice, so nobody can take a new group for an old one.
    last: GroupId,
}

#[derive(Clone, Copy, Debug)]
struct Member {
    group: GroupId,
    /// It stays in this group as long as it runs.
    is_settled: bool,
    /// When it was seen for the first time.
    first: Mono,
}

#[derive(Debug, Default)]
struct Group {
    /// The oldest first. That one gives the group its name.
    members: Vec<ProcId>,
    /// Whether somebody has come to stay. Before that, the group is only a guess.
    is_settled: bool,
    bond: Option<Bond>,
    face: Option<(Source, Face)>,
    presence: Presence,
}

impl Grouper {
    pub fn new(facts: Facts) -> Self {
        Self {
            facts,
            members: HashMap::new(),
            groups: BTreeMap::new(),
            bonds: HashMap::new(),
            last: GroupId(0),
        }
    }

    /// Gives every new process a group, and forgets those that ended.
    pub fn update(&mut self, known: &Known<'_>) {
        for id in known.ended {
            if let Some(member) = self.members.remove(id) {
                self.leave(*id, member.group);
            }
        }
        let hosts = known.hosts();
        // Parents are older than their children. So they have a place before these look for one.
        for row in known.procs {
            let first = match self.members.get(&row.id) {
                Some(member) if member.is_settled => continue,
                Some(member) => member.first,
                None => {
                    let guess = self.rules(known, &hosts).guess(row);
                    let group = guess.unwrap_or_else(|| self.found());
                    self.put(row.id, group, known.at, false);
                    known.at
                }
            };
            match self.rules(known, &hosts).settle(row, first) {
                Decision::Wait => {}
                Decision::Join(group) => self.put(row.id, group, first, true),
                Decision::Own(bond) => {
                    let group = self.own_group(row.id);
                    self.put(row.id, group, first, true);
                    if let Some(bond) = bond {
                        self.groups.entry(group).or_default().bond = Some(bond.clone());
                        self.bonds.insert(bond, group);
                    }
                }
            }
        }
    }

    pub fn group_of(&self, id: ProcId) -> Option<GroupId> {
        self.members.get(&id).map(|member| member.group)
    }

    fn rules<'a>(&'a self, known: &'a Known<'a>, hosts: &'a Hosts<'a>) -> Rules<'a> {
        Rules {
            facts: &self.facts,
            known,
            hosts,
            members: &self.members,
            bonds: &self.bonds,
        }
    }

    fn found(&mut self) -> GroupId {
        self.last.0 += 1;
        self.last
    }

    /// The group in which it was so far, if that one was founded for it. So the row of most apps
    /// stays the same when their first guess becomes final.
    fn own_group(&mut self, id: ProcId) -> GroupId {
        let before = self.group_of(id).filter(|group| {
            let group = self.groups.get(group);
            group.is_some_and(|group| !group.is_settled && group.members.first() == Some(&id))
        });
        before.unwrap_or_else(|| self.found())
    }

    /// Puts a process into a group and takes it out of the one before.
    fn put(&mut self, id: ProcId, group: GroupId, first: Mono, is_settled: bool) {
        let member = Member {
            group,
            is_settled,
            first,
        };
        let before = self.members.insert(id, member).map(|before| before.group);
        if let Some(before) = before.filter(|before| *before != group) {
            self.leave(id, before);
        }
        let place = self.groups.entry(group).or_default();
        place.is_settled |= is_settled;
        if before != Some(group) {
            let younger = place
                .members
                .partition_point(|other| by_age(other) < by_age(&id));
            place.members.insert(younger, id);
        }
    }

    fn leave(&mut self, id: ProcId, group: GroupId) {
        let Entry::Occupied(mut place) = self.groups.entry(group) else {
            return;
        };
        place.get_mut().members.retain(|member| *member != id);
        if place.get().members.is_empty()
            && let Some(bond) = place.remove().bond
        {
            self.bonds.remove(&bond);
        }
    }
}

fn by_age(id: &ProcId) -> (u64, u32) {
    (id.start, id.pid)
}
