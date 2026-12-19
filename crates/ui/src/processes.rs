//! What the page Processes shows, made from a snapshot (`system.md` 10): a sentence about what is
//! selected, the head of the table with the totals, and the rows by section.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use tasklumen_core::model::{
    AppGroup, Column, Eco, GroupId, ProcClass, ProcId, ProcRow, RowRef, Section, Sig, Snapshot, Sum,
};
use tasklumen_core::rules::{Arg, ArgName};
use tasklumen_i18n::{Texts, Value};

use crate::now::MISSING;

/// The columns of numbers, in their order on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Measure {
    Processor,
    Memory,
    Disk,
    Network,
    Graphics,
}

impl Measure {
    pub(crate) const ALL: [Self; 5] = [
        Self::Processor,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Graphics,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Processor => "resource-processor",
            Self::Memory => "resource-memory",
            Self::Disk => "resource-disk",
            Self::Network => "resource-network",
            Self::Graphics => "resource-graphics",
        }
    }

    /// What the probe has to read for it.
    pub(crate) fn column(self) -> Column {
        match self {
            Self::Processor => Column::Cpu,
            Self::Memory => Column::Memory,
            Self::Disk => Column::Disk,
            Self::Network => Column::Network,
            Self::Graphics => Column::Gpu,
        }
    }

    /// The number of a process, in the unit of the column.
    fn of_process(self, row: &ProcRow) -> Sig<f32> {
        match self {
            Self::Processor => row.cpu.map(|cpu| cpu.get()),
            Self::Memory => Sig::Value(row.ws_private as f32),
            Self::Disk => row.disk.map(|disk| disk.total()),
            Self::Network => row.net.map(|net| net.total()),
            Self::Graphics => row.gpu.map(|gpu| gpu.load.get()),
        }
    }

    /// The number of an app, and whether some of its processes could not be read.
    pub(crate) fn of_group(self, group: &AppGroup) -> (Sig<f32>, bool) {
        fn of<T: Copy>(sum: &Sum<T>, get: impl Fn(T) -> f32) -> (Sig<f32>, bool) {
            (sum.value.map(get), sum.partial)
        }
        let sum = &group.sum;
        match self {
            Self::Processor => of(&sum.cpu, |cpu| cpu.get()),
            Self::Memory => (Sig::Value(sum.ws_private as f32), false),
            Self::Disk => of(&sum.disk, |disk| disk.total()),
            Self::Network => of(&sum.net, |net| net.total()),
            Self::Graphics => of(&sum.gpu, |gpu| gpu.load.get()),
        }
    }

    /// As the table writes it (`system.md` 10.5): memory in GB with two decimals, the others with
    /// one. Something that is not 0 is never written as 0.
    pub(crate) fn text(self, value: f32) -> String {
        if value <= 0. {
            return "0".to_owned();
        }
        match self {
            Self::Processor | Self::Graphics => format!("{:.1}%", (value * 100.).max(0.1)),
            Self::Memory => format!("{:.2} GB", (value / GIB).max(0.01)),
            Self::Disk => format!("{:.1} MB/s", (value / MIB).max(0.1)),
            Self::Network => format!("{:.1} Mbps", (value * 8. / 1e6).max(0.1)),
        }
    }
}

const GIB: f32 = 1024. * 1024. * 1024.;
const MIB: f32 = 1024. * 1024.;

/// How the user has set the table up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct View {
    /// `None`: by name.
    pub(crate) sort: Option<Measure>,
    pub(crate) selected: Option<RowRef>,
    /// Apps whose processes are shown.
    pub(crate) open: HashSet<GroupId>,
    /// What the user typed into the search field (`system.md` 10.7). Empty: no filter.
    pub(crate) filter: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            sort: Some(Measure::Memory),
            selected: None,
            open: HashSet::new(),
            filter: String::new(),
        }
    }
}

/// One number of a row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) text: String,
    /// From 0 to 1 of the largest app in the list, for the bar. `None`: no bar.
    pub(crate) bar: Option<f32>,
    /// The largest app of the column: written in 700.
    pub(crate) top: bool,
    pub(crate) zero: bool,
    /// Some processes could not be read, so the real number may be higher.
    pub(crate) partial: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The name of a section: Apps, Background, Windows.
    Section,
    App,
    /// A process inside an opened app.
    Process,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) kind: Kind,
    /// What a click selects. `None` for a section.
    pub(crate) id: Option<RowRef>,
    pub(crate) name: String,
    /// The number of processes, a PID or a state.
    pub(crate) detail: Option<String>,
    /// For an app with more than one process: whether they are shown.
    pub(crate) open: Option<bool>,
    pub(crate) cells: Vec<Cell>,
    /// The app of the finding.
    pub(crate) lit: bool,
    pub(crate) selected: bool,
    /// The letters of the name that the filter found: drawn in 700 with a line under them.
    pub(crate) found: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Head {
    pub(crate) measure: Measure,
    pub(crate) name: String,
    pub(crate) total: String,
    pub(crate) sorted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Table {
    /// "Northwind Browser is using 4.1 GB of memory in 23 processes."
    pub(crate) title: String,
    pub(crate) name: String,
    /// "142 processes".
    pub(crate) count: String,
    pub(crate) heads: Vec<Head>,
    pub(crate) rows: Vec<Row>,
    /// While the filter is on: the link under the last hit, "Show all 142 processes".
    pub(crate) show_all: Option<String>,
}

pub(crate) fn table(snapshot: Option<&Snapshot>, view: &View, texts: &Texts) -> Option<Table> {
    let snapshot = snapshot?;
    let procs = snapshot.procs.data.value()?;
    let apps = snapshot.apps.data.value()?;
    let text =
        |id: &str, args: &[(&str, Value)]| texts.text(id, args).unwrap_or_else(|| id.to_owned());
    let count = |n: usize| Value::Number(n as f64);
    // Network per app needs the service. Without it the column would be dashes only.
    let measures: Vec<Measure> = Measure::ALL
        .into_iter()
        .filter(|measure| {
            *measure != Measure::Network
                || apps
                    .iter()
                    .any(|group| group.sum.net.value.value().is_some())
        })
        .collect();
    let lit = snapshot
        .verdict
        .as_deref()
        .filter(|verdict| !verdict.ended)
        .and_then(|verdict| verdict.headline.as_ref())
        .and_then(|finding| match finding.args.get(ArgName::App) {
            Some(Arg::App { group, .. }) => Some(*group),
            _ => None,
        });

    // The scale of each column comes from its largest app.
    let largest = |measure: Measure| {
        apps.iter()
            .filter_map(|group| measure.of_group(group).0.value().copied())
            .fold(0., f32::max)
    };
    let scales: Vec<f32> = measures.iter().map(|measure| largest(*measure)).collect();
    let cell = |at: usize, value: (Sig<f32>, bool), bar: bool| {
        let measure = measures[at];
        match value.0 {
            Sig::Value(number) => Cell {
                text: measure.text(number),
                bar: (bar && scales[at] > 0.).then(|| (number / scales[at]).clamp(0., 1.)),
                top: number > 0. && number >= scales[at],
                zero: number <= 0.,
                partial: value.1,
            },
            Sig::Unavailable(_) => Cell {
                text: MISSING.to_owned(),
                bar: None,
                top: false,
                zero: false,
                partial: false,
            },
        }
    };
    let key = |value: (Sig<f32>, bool)| value.0.value().copied().unwrap_or(-1.);
    let query = view.filter.trim();
    let filtering = !query.is_empty();
    let hit = |group: &AppGroup| filter(query, group, procs, texts);

    let mut rows = Vec::new();
    for (section, id) in [
        (Section::App, "processes-group-apps"),
        (Section::Background, "processes-group-background"),
        (Section::Windows, "processes-group-windows"),
    ] {
        let mut groups: Vec<&AppGroup> = apps
            .iter()
            .filter(|group| group.section == section)
            .filter(|group| !filtering || hit(group).is_some())
            .collect();
        if groups.is_empty() {
            continue;
        }
        match view.sort {
            Some(measure) => {
                groups.sort_by(|a, b| key(measure.of_group(b)).total_cmp(&key(measure.of_group(a))))
            }
            None => groups.sort_by_key(|group| texts.title(&group.title).to_lowercase()),
        }
        rows.push(Row {
            kind: Kind::Section,
            id: None,
            name: text(id, &[]),
            detail: Some(format!("({})", groups.len())),
            open: None,
            cells: Vec::new(),
            lit: false,
            selected: false,
            found: None,
        });
        for group in groups {
            let members = group.members.len();
            // While filtering, every app is closed.
            let open = !filtering && view.open.contains(&group.id);
            let id = RowRef::App(group.id);
            rows.push(Row {
                kind: Kind::App,
                id: Some(id),
                name: texts.title(&group.title),
                detail: state(group, procs, texts)
                    .or_else(|| (members > 1).then(|| format!("({members})"))),
                open: (members > 1).then_some(open),
                cells: (0..measures.len())
                    .map(|at| cell(at, measures[at].of_group(group), true))
                    .collect(),
                lit: lit == Some(group.id),
                selected: view.selected == Some(id),
                found: hit(group).flatten(),
            });
            if open {
                let mut members: Vec<&ProcRow> = group
                    .members
                    .iter()
                    .filter_map(|member| procs.get(*member))
                    .collect();
                if let Some(measure) = view.sort {
                    members.sort_by(|a, b| {
                        key((measure.of_process(b), false))
                            .total_cmp(&key((measure.of_process(a), false)))
                    });
                }
                for member in members {
                    let id = RowRef::Process(member.id);
                    rows.push(Row {
                        kind: Kind::Process,
                        id: Some(id),
                        name: member.name.to_string(),
                        detail: Some(format!("PID {}", member.id.pid)),
                        open: None,
                        cells: (0..measures.len())
                            .map(|at| cell(at, (measures[at].of_process(member), false), true))
                            .collect(),
                        lit: false,
                        selected: view.selected == Some(id),
                        found: None,
                    });
                }
            }
        }
    }

    let heads = measures
        .iter()
        .map(|measure| {
            let total: Option<f32> = match measure {
                Measure::Processor => snapshot
                    .cpu
                    .data
                    .value()
                    .and_then(|cpu| cpu.total.value().map(|total| total.get())),
                Measure::Memory => snapshot
                    .mem
                    .data
                    .value()
                    .map(|mem| mem.total.saturating_sub(mem.available) as f32),
                _ => {
                    let values: Vec<f32> = apps
                        .iter()
                        .filter_map(|group| measure.of_group(group).0.value().copied())
                        .collect();
                    (!values.is_empty()).then(|| values.iter().sum())
                }
            };
            Head {
                measure: *measure,
                name: text(measure.name(), &[]),
                total: total.map_or(MISSING.to_owned(), |total| measure.text(total)),
                sorted: view.sort == Some(*measure),
            }
        })
        .collect();

    let size = |bytes: u64| Value::Text(texts.units().bytes(bytes));
    let title = match view.selected {
        Some(RowRef::App(id)) if let Some(group) = apps.group(id) => text(
            "processes-selected",
            &[
                ("count", count(group.members.len())),
                ("app", Value::Text(texts.title(&group.title))),
                ("size", size(group.sum.ws_private)),
            ],
        ),
        Some(RowRef::Process(id)) if let Some(row) = procs.get(id) => text(
            "processes-selected-one",
            &[
                ("name", Value::Text(row.name.to_string())),
                ("pid", Value::Number(f64::from(row.id.pid))),
                ("size", size(row.ws_private)),
            ],
        ),
        _ if filtering => text(
            "processes-found",
            &[
                ("count", count(hits(&rows, apps))),
                ("text", Value::Text(query.to_owned())),
            ],
        ),
        _ => {
            let memory: u64 = procs.rows.iter().map(|row| row.ws_private).sum();
            text(
                "processes-none",
                &[("count", count(procs.rows.len())), ("size", size(memory))],
            )
        }
    };
    let total = procs.rows.len();
    Some(Table {
        title,
        name: text("processes-name", &[]),
        count: if filtering {
            text(
                "processes-hits",
                &[("hits", count(hits(&rows, apps))), ("total", count(total))],
            )
        } else {
            text("processes-count", &[("count", count(total))])
        },
        heads,
        rows,
        show_all: filtering.then(|| text("processes-show-all", &[("count", count(total))])),
    })
}

/// The processes of the apps in the table.
fn hits(rows: &[Row], apps: &tasklumen_core::model::AppTable) -> usize {
    rows.iter()
        .filter_map(|row| match row.id {
            Some(RowRef::App(id)) => apps.group(id).map(|group| group.members.len()),
            _ => None,
        })
        .sum()
}

/// Whether the filter keeps an app: by its name, its publisher, the name of one of its processes
/// or a PID. `Some(None)`: kept, but its own name does not hold the letters.
fn filter(
    query: &str,
    group: &AppGroup,
    procs: &tasklumen_core::model::ProcSnapshot,
    texts: &Texts,
) -> Option<Option<Range<usize>>> {
    if query.is_empty() {
        return Some(None);
    }
    if let Some(found) = find(&texts.title(&group.title), query) {
        return Some(Some(found));
    }
    let digits = query.chars().all(|letter| letter.is_ascii_digit());
    let other = group
        .publisher
        .as_deref()
        .is_some_and(|publisher| find(publisher, query).is_some())
        || group.members.iter().any(|id| {
            (digits && id.pid.to_string().starts_with(query))
                || procs
                    .get(*id)
                    .is_some_and(|row| find(&row.name, query).is_some())
        });
    other.then_some(None)
}

/// Where `query` is in `text`, whatever the case of the letters. The range is in bytes of `text`.
pub(crate) fn find(text: &str, query: &str) -> Option<Range<usize>> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return None;
    }
    text.char_indices().find_map(|(start, _)| {
        let mut need = query.as_slice();
        let mut end = start;
        for (offset, letter) in text[start..].char_indices() {
            if need.is_empty() {
                break;
            }
            let lower: Vec<char> = letter.to_lowercase().collect();
            need = need.strip_prefix(lower.as_slice())?;
            end = start + offset + letter.len_utf8();
        }
        need.is_empty().then_some(start..end)
    })
}

/// "Not responding", "Paused" or "Efficiency mode", if all of the app is in that state.
fn state(
    group: &AppGroup,
    procs: &tasklumen_core::model::ProcSnapshot,
    texts: &Texts,
) -> Option<String> {
    use tasklumen_core::model::{Eco, ProcState};
    let lead = procs.get(group.lead)?;
    let id = match (lead.state, lead.eco) {
        (ProcState::NotResponding, _) => "processes-state-not-responding",
        (ProcState::Suspended, _) => "processes-state-paused",
        (_, Sig::Value(Eco::EfficiencyMode)) => "processes-state-efficiency",
        _ => return None,
    };
    texts.text(id, &[])
}

/// What the selected row allows (`system.md` 10.1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub(crate) name: String,
    /// The processes it is made of: all of an app, or one.
    pub(crate) ids: Vec<ProcId>,
    /// It has a window of this user that can be asked to close.
    pub(crate) closable: bool,
    /// A part of Windows: it is not offered to end it.
    pub(crate) windows: bool,
}

pub(crate) fn target(
    snapshot: Option<&Snapshot>,
    selected: RowRef,
    texts: &Texts,
) -> Option<Target> {
    let snapshot = snapshot?;
    let apps = snapshot.apps.data.value()?;
    let procs = snapshot.procs.data.value()?;
    let of = |group: &AppGroup| {
        (
            group.closable == Sig::Value(true) && group.section != Section::Windows,
            group.section == Section::Windows,
        )
    };
    match selected {
        RowRef::App(id) => {
            let group = apps.group(id)?;
            let (closable, windows) = of(group);
            // The process that gives the app its name ends last: it may take the others along.
            let mut ids: Vec<ProcId> = group
                .members
                .iter()
                .copied()
                .filter(|id| *id != group.lead)
                .collect();
            ids.push(group.lead);
            Some(Target {
                name: texts.title(&group.title),
                ids,
                closable,
                windows,
            })
        }
        RowRef::Process(id) => {
            let row = procs.get(id)?;
            let (closable, windows) = apps.group(row.group).map_or((false, true), of);
            Some(Target {
                name: row.name.to_string(),
                ids: vec![id],
                closable,
                windows,
            })
        }
    }
}

/// What the menu of a row offers for what is selected (`system.md` 10.6).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offer {
    pub(crate) target: Target,
    /// What "End task and everything it started" ends: the processes that it started, and those
    /// that these started, the last started first; then the target. `None` if it started nothing.
    pub(crate) tree: Option<Target>,
    /// The processes whose efficiency mode can be changed from here.
    pub(crate) eco: Vec<ProcId>,
    /// The entry turns efficiency mode on; off if all of them have it already.
    pub(crate) eco_on: bool,
    /// The program file of the app, or of the process.
    pub(crate) file: Option<Arc<str>>,
    /// The name and the PID, with a tab between them.
    pub(crate) copy: String,
}

pub(crate) fn offer(snapshot: Option<&Snapshot>, selected: RowRef, texts: &Texts) -> Option<Offer> {
    let target = target(snapshot, selected, texts)?;
    let snapshot = snapshot?;
    let procs = snapshot.procs.data.value()?;
    let apps = snapshot.apps.data.value()?;
    let lead = *target.ids.last()?;

    let mut children: HashMap<ProcId, Vec<ProcId>> = HashMap::new();
    for row in &procs.rows {
        if let Some(parent) = row.parent {
            children.entry(parent).or_default().push(row.id);
        }
    }
    let mut started: Vec<ProcId> = Vec::new();
    let mut next = target.ids.clone();
    while let Some(id) = next.pop() {
        for child in children.get(&id).into_iter().flatten() {
            if !target.ids.contains(child) && !started.contains(child) {
                started.push(*child);
                next.push(*child);
            }
        }
    }
    let tree = (!started.is_empty()).then(|| {
        started.reverse();
        Target {
            ids: started
                .into_iter()
                .chain(target.ids.iter().copied())
                .collect(),
            ..target.clone()
        }
    });

    let windows = |row: &ProcRow| {
        apps.group(row.group)
            .is_none_or(|group| group.section == Section::Windows)
    };
    let eco: Vec<&ProcRow> = target
        .ids
        .iter()
        .filter_map(|id| procs.get(*id))
        .filter(|row| {
            row.class == ProcClass::Program && row.critical == Sig::Value(false) && !windows(row)
        })
        .collect();
    // Only what is known counts: efficiency mode is read for the rows on the screen.
    let known: Vec<Eco> = eco
        .iter()
        .filter_map(|row| row.eco.value().copied())
        .collect();
    let eco_on = known.is_empty() || known.iter().any(|eco| *eco != Eco::EfficiencyMode);
    let file = procs
        .get(lead)
        .and_then(|row| row.slow.as_ref())
        .and_then(|slow| slow.path.value().cloned());
    let copy = format!("{}\t{}", target.name, lead.pid);
    Some(Offer {
        eco: eco.iter().map(|row| row.id).collect(),
        eco_on,
        file,
        copy,
        tree,
        target,
    })
}

/// The processes that the table needs the expensive columns for: those of opened apps, and the
/// one that gives the selected app its name, for its program file.
pub(crate) fn shown(snapshot: Option<&Snapshot>, view: &View) -> Vec<ProcId> {
    let Some(apps) = snapshot.and_then(|snapshot| snapshot.apps.data.value()) else {
        return Vec::new();
    };
    let selected = match view.selected {
        Some(RowRef::App(id)) => apps.group(id).map(|group| group.lead),
        Some(RowRef::Process(id)) => Some(id),
        None => None,
    };
    view.open
        .iter()
        .filter_map(|id| apps.group(*id))
        .flat_map(|group| group.members.iter().copied())
        .chain(selected)
        .collect()
}

#[cfg(test)]
mod tests;
