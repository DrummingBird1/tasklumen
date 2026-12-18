//! Helps the rules with what stands below a sentence: the reason and the picture.

use super::{
    Arg, Bar, BarName, Picture, ReasonId, VariantId,
    candidate::{bits, bytes, share, speed},
    math::seconds,
    reading::Now,
    sweep::Amounts,
    track::Minute,
};
use crate::model::{Cadence, Column, GroupId, Mono, SignalId};
use smallvec::{SmallVec, smallvec};

/// Keeps a line as long as it is true. Another one that is better takes its place only after it has
/// been true for a while, so that the line does not change all the time.
///
/// `K` is what the line is about. When that changes, the line is chosen anew.
#[derive(Clone, Debug)]
pub(super) struct Lines<K, L> {
    shown: Option<(K, L)>,
    better: Option<(L, Mono)>,
}

/// The reason below a sentence.
pub(super) type Reasons = Lines<VariantId, ReasonId>;

impl<K, L> Default for Lines<K, L> {
    fn default() -> Self {
        Self {
            shown: None,
            better: None,
        }
    }
}

impl<K: Copy + PartialEq, L: Copy + PartialEq> Lines<K, L> {
    /// `rows`: the lines with their tests, the best one first. `otherwise` is always true.
    pub(super) fn choose(
        &mut self,
        now: &Now<'_>,
        about: K,
        rows: &[(L, bool)],
        otherwise: L,
    ) -> L {
        let mut rows = rows.to_vec();
        rows.push((otherwise, true));
        self.first(now, about, &rows, None).unwrap_or(otherwise)
    }

    /// The same if none of them is always true. `stays`: its test only says when it comes. Once it
    /// is shown it is true until another one takes its place.
    pub(super) fn first(
        &mut self,
        now: &Now<'_>,
        about: K,
        rows: &[(L, bool)],
        stays: Option<L>,
    ) -> Option<L> {
        let mut holding = rows.iter().filter(|(_, holds)| *holds).map(|(id, _)| *id);
        let first = holding.clone().next()?;
        let mut line = match self.shown {
            Some((before, id))
                if before == about && (Some(id) == stays || holding.any(|one| one == id)) =>
            {
                id
            }
            _ => first,
        };
        if line == first {
            self.better = None;
        } else {
            let since = match self.better {
                Some((id, since)) if id == first => since,
                _ => now.clock.now,
            };
            self.better = Some((first, since));
            if now.clock.since(since) >= seconds(now.limits.rank.moment_s) {
                line = first;
                self.better = None;
            }
        }
        self.shown = Some((about, line));
        Some(line)
    }
}

/// What a picture of the apps shows, in the unit of their [`Amounts`].
#[derive(Clone, Debug)]
pub(super) struct Apps {
    pub(super) by: Column,
    /// All that is in use, also by no app. `None`: nobody knows.
    pub(super) used: Option<f64>,
    /// What is left. Only for memory.
    pub(super) free: Option<f64>,
    pub(super) lit: Option<Lit>,
}

/// What the sentence is about.
#[derive(Clone, Debug)]
pub(super) struct Lit {
    pub(super) groups: SmallVec<[GroupId; 4]>,
    /// `None`: the name of the app.
    pub(super) name: Option<BarName>,
    /// The number in the sentence.
    pub(super) value: f64,
}

impl Lit {
    pub(super) fn app(group: GroupId, value: f64) -> Self {
        Self {
            groups: smallvec![group],
            name: None,
            value,
        }
    }
}

/// What an app uses of one thing, and how that is written.
type Amount = (fn(&Amounts) -> Option<f64>, fn(f64) -> Arg);

/// The apps side by side, if their readings still say something about this moment.
pub(super) fn apps(now: &Now<'_>, what: Apps) -> Picture {
    compare(now, what).unwrap_or(Picture::None)
}

fn compare(now: &Now<'_>, what: Apps) -> Option<Picture> {
    const MOST: usize = 12;
    let (sweep, table) = now.fresh_apps().zip(now.frame.apps.get())?;
    let (amount, arg): Amount = match what.by {
        Column::Cpu => (|it| it.cpu, share),
        Column::Memory => (|it| it.memory, bytes),
        Column::Commit => (|it| it.commit, bytes),
        Column::Disk => (|it| it.disk, speed),
        Column::Network => (|it| it.net, |bytes| bits(bytes * 8.)),
        Column::Gpu => (|it| it.gpu, share),
        _ => return None,
    };
    let is_old = match what.by {
        Column::Disk => !is_fresh(now, sweep.disk),
        Column::Network => !is_fresh(now, sweep.net),
        Column::Gpu => !is_fresh(now, sweep.gpu),
        _ => false,
    };
    let all = amount(&sweep.all).filter(|_| !is_old)?;

    let mut bars = Vec::with_capacity(MOST);
    let mut shown = 0.;
    if let Some(lit) = &what.lit {
        let title = || {
            table
                .group(*lit.groups.first()?)
                .map(|app| app.title.clone())
        };
        bars.push(Bar {
            groups: lit.groups.clone(),
            name: lit.name.clone().or_else(|| title().map(BarName::App))?,
            value: arg(lit.value),
            lit: true,
        });
        shown += lit.value;
    }
    for (group, value) in sweep.largest(amount) {
        if bars.len() == MOST || value <= 0. {
            break;
        }
        let is_lit = what.lit.iter().any(|lit| lit.groups.contains(&group));
        // The rest of them is among the others.
        let Some(app) = table.group(group).filter(|_| !is_lit) else {
            continue;
        };
        bars.push(Bar {
            groups: smallvec![group],
            name: BarName::App(app.title.clone()),
            value: arg(value),
            lit: false,
        });
        shown += value;
    }
    if bars.is_empty() {
        return None;
    }
    // The value of an app is that of its busiest engine on any card, so these do not add up.
    let adds_up = what.by != Column::Gpu;
    let others = (all - shown).max(0.);
    let no_app = what.used.map(|used| used - shown - others);
    Some(Picture::Apps {
        by: what.by,
        bars,
        others: (adds_up && others > 0.).then(|| arg(others)),
        no_app: no_app.filter(|rest| adds_up && *rest >= 0.).map(arg),
        free: what.free.map(arg),
    })
}

/// The apps by what they really read from the disks and write to them.
pub(super) fn apps_on_disk(now: &Now<'_>, lit: Option<Lit>) -> Picture {
    apps(
        now,
        Apps {
            by: Column::Disk,
            used: now.fresh_apps().and_then(|sweep| sweep.moved),
            free: None,
            lit,
        },
    )
}

/// `total`: how busy the sentence says that the processor is. `None`: it does not say it.
pub(super) fn apps_on_processor(now: &Now<'_>, total: Option<f64>, lit: Option<Lit>) -> Picture {
    apps(
        now,
        Apps {
            by: Column::Cpu,
            used: total.or_else(|| now.fresh_apps()?.cpu),
            free: None,
            lit,
        },
    )
}

/// `free`: what the sentence says is free.
pub(super) fn apps_in_memory(now: &Now<'_>, free: f64, lit: Option<Lit>) -> Picture {
    apps(
        now,
        Apps {
            by: Column::Memory,
            used: now.mem.installed.map(|installed| installed - free),
            free: Some(free),
            lit,
        },
    )
}

pub(super) fn is_fresh(now: &Now<'_>, cadence: Option<Cadence>) -> bool {
    cadence.is_some_and(|cadence| cadence.can_name(now.clock.now))
}

/// What each process moves on the disks can be read, and was read a short time ago.
pub(super) fn disk_is_counted(now: &Now<'_>) -> bool {
    let sweep = now.fresh_apps();
    sweep.is_some_and(|sweep| is_fresh(now, sweep.disk))
}

/// The last minute of a reading, with the line from which it counts. `number` is the one in the
/// sentence or in the reason.
pub(super) fn series(
    now: &Now<'_>,
    signal: SignalId,
    minute: &Minute,
    arg: fn(f64) -> Arg,
    number: f64,
    limit: f64,
) -> Picture {
    Picture::Series {
        signal,
        step_s: 1,
        values: minute.seconds(now.clock.now),
        now: arg(number),
        limit: Some(arg(limit)),
    }
}
