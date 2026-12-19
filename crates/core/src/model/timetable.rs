//! How often things are read, and when a reading is too old to be shown as current.

use super::{Consumer, Demand, Mono, Page, PerfView, SignalId, SignalSet, Speed, Surface, Why};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A group of readings with the same period.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Row {
    /// Processor, memory, paging and disks.
    Fast,
    /// The list of all processes.
    Sweep,
    /// Windows that do not respond, and the app in front.
    Windows,
    /// Network adapters and TCP.
    Net,
    /// Load and memory of the graphics cards.
    Gpu,
    /// Load of the graphics cards per process. Expensive.
    GpuProcess,
    /// Speed limits because of heat or power.
    Limit,
    /// Free space on the drives.
    Space,
    /// Performance counters that only a page shows: processor speed and utility, what the memory
    /// holds.
    PagePdh,
    /// What the optional service measures.
    Service,
    /// Columns that need a handle to the process, for the rows on the screen.
    Columns,
    /// Who uses which port.
    Ports,
    /// Temperature, fan and power of the graphics cards.
    GpuSensors,
    /// Memory of the graphics cards per process.
    GpuProcessMemory,
    /// Temperature of the disks.
    DiskTemp,
    /// Who is signed in.
    Sessions,
    /// Services and the power supply. Windows reports most changes, and everything is read again every
    /// minute in case a report got lost.
    Minute,
    /// Whether Windows waits for a restart.
    RestartPending,
    /// Reported by Windows when it changes.
    Push,
    /// Read once, and again when the hardware changes.
    Once,
}

impl Row {
    pub const ALL: &[Self] = &[
        Self::Fast,
        Self::Sweep,
        Self::Windows,
        Self::Net,
        Self::Gpu,
        Self::GpuProcess,
        Self::Limit,
        Self::Space,
        Self::PagePdh,
        Self::Service,
        Self::Columns,
        Self::Ports,
        Self::GpuSensors,
        Self::GpuProcessMemory,
        Self::DiskTemp,
        Self::Sessions,
        Self::Minute,
        Self::RestartPending,
        Self::Push,
        Self::Once,
    ];

    /// The signals of this row that give a finding the name of an app. Reading them is expensive,
    /// so outside their page they are read only while a finding needs the name.
    fn names_from(self) -> SignalSet {
        match self {
            Self::GpuProcess => SignalSet::of(&[SignalId::ProcGpu]),
            Self::Service => SignalSet::of(&[SignalId::ProcDisk, SignalId::ProcNet]),
            _ => SignalSet::EMPTY,
        }
    }
}

/// One cell of the table of periods.
#[derive(Clone, Copy)]
enum Cell {
    /// Seconds.
    S(u16),
    /// The same, but only while a finding takes the name of an app from it.
    Name(u16),
    No,
    Off,
    /// It has no period.
    Change,
}

/// The periods of one row. A minimised window counts like the tray.
struct Periods {
    /// The page cannot do without it.
    page: Cell,
    /// Any other page is visible.
    other: Cell,
    tray: Cell,
    /// In the tray, while a rule that has to decide quickly waits for more readings.
    pending: Cell,
    /// In the tray, while the battery saver is on.
    saver: Cell,
}

impl Row {
    fn periods(self) -> Periods {
        use Cell::{Change, Name, No, Off, S};
        let [page, other, tray, pending, saver] = match self {
            //                     page    other     tray    pending   saver
            Self::Fast => [S(1), S(1), S(1), S(1), S(2)],
            Self::Sweep => [S(1), S(1), S(5), S(2), S(10)],
            Self::Windows => [S(2), S(2), S(5), S(5), S(10)],
            Self::Net => [S(1), S(2), S(10), S(10), S(10)],
            Self::Gpu => [S(1), S(2), S(10), S(10), Off],
            Self::GpuProcess => [S(2), Name(10), No, Name(10), Off],
            Self::Limit => [S(5), S(5), S(10), S(10), S(10)],
            Self::Space => [S(30), S(30), S(60), S(60), S(120)],
            Self::PagePdh => [S(1), No, No, No, No],
            Self::Service => [S(1), Name(2), No, Name(2), No],
            Self::Columns => [S(5), No, No, No, No],
            Self::Ports => [S(2), No, No, No, No],
            Self::GpuSensors => [S(2), No, No, No, No],
            Self::GpuProcessMemory => [S(5), No, No, No, No],
            Self::DiskTemp => [S(30), No, No, No, No],
            Self::Sessions => [S(5), No, No, No, No],
            Self::Minute => [S(2), S(60), S(60), S(60), S(60)],
            Self::RestartPending => [S(600); 5],
            Self::Push | Self::Once => [Change; 5],
        };
        Periods {
            page,
            other,
            tray,
            pending,
            saver,
        }
    }
}

/// What happens with a row at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Every(Duration),
    /// It has no period: it is read once, or Windows reports it.
    OnChange,
    /// Nobody needs it now.
    Idle,
    /// Switched off to save power.
    Paused,
}

impl Pace {
    fn stopped(self) -> bool {
        matches!(self, Self::Idle | Self::Paused)
    }
}

/// Everything that decides the periods.
#[derive(Clone, Copy, Debug)]
pub struct Needs<'a> {
    pub demands: &'a [(Consumer, Demand)],
    /// The setting of the user.
    pub speed: Speed,
    pub battery_saver: bool,
    /// What a rule wants that has to decide quickly and waits for more readings.
    pub pending: SignalSet,
    /// What the finding on the screen takes the name of its app from.
    pub shown: SignalSet,
}

/// The pace of every row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timetable([Slot; Row::ALL.len()]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    pace: Pace,
    /// Since when it has this pace.
    since: Mono,
    /// Since when nobody has read it, if so.
    stopped: Option<Mono>,
    /// Readings from before this moment belong to an earlier use of the row.
    valid_from: Mono,
    /// To save power, it is read this many times less often than planned.
    stretch: u32,
}

impl Timetable {
    /// The second reading comes this soon, because a load needs two readings.
    pub const SECOND_READING: Duration = Duration::from_millis(150);

    /// The last value of a page that was left is kept for this long.
    const KEPT: Duration = Duration::from_secs(10);

    /// The sweep is the basis of everything else, so it never gets slower than this.
    const SLOWEST_SWEEP: Duration = Duration::from_secs(10);

    /// Nothing runs except what Windows reports by itself.
    pub fn idle(now: Mono) -> Self {
        Self(std::array::from_fn(|place| {
            let pace = match Row::ALL[place] {
                Row::Push | Row::Once => Pace::OnChange,
                _ => Pace::Idle,
            };
            Slot {
                pace,
                since: now,
                stopped: pace.stopped().then_some(now),
                valid_from: Mono(0),
                stretch: 1,
            }
        }))
    }

    /// Until the second reading: only what the first frame with real numbers needs.
    pub fn at_start(now: Mono) -> Self {
        let mut table = Self::idle(now);
        table.set(now, Row::Fast, Pace::Every(Self::SECOND_READING));
        table.set(now, Row::Sweep, Pace::Every(Self::SECOND_READING));
        table
    }

    /// Decides the pace of every row again. Of several needs the shortest period wins.
    pub fn plan(&mut self, now: Mono, needs: &Needs<'_>) {
        for row in Row::ALL {
            self.set(now, *row, pace_for(*row, needs));
        }
    }

    pub fn set(&mut self, now: Mono, row: Row, pace: Pace) {
        let slot = &mut self.0[row as usize];
        if slot.pace == pace {
            return;
        }
        if pace.stopped() {
            slot.stopped.get_or_insert(now);
        } else if let Some(stopped) = slot.stopped.take()
            && now.since(stopped) > Self::KEPT
        {
            slot.valid_from = now;
        }
        slot.pace = pace;
        slot.since = now;
    }

    /// Makes a row run `times` less often than planned; 1 is as planned. The new period counts for
    /// the age of its readings too.
    pub fn stretch(&mut self, now: Mono, row: Row, times: u32) {
        let slot = &mut self.0[row as usize];
        let times = times.max(1);
        if slot.stretch != times {
            slot.stretch = times;
            slot.since = now;
        }
    }

    pub fn stretched(&self, row: Row) -> u32 {
        self.0[row as usize].stretch
    }

    pub fn pace(&self, row: Row) -> Pace {
        let slot = &self.0[row as usize];
        match slot.pace {
            Pace::Every(planned) => {
                let longest = match row {
                    Row::Sweep => planned.max(Self::SLOWEST_SWEEP),
                    _ => Duration::MAX,
                };
                Pace::Every(planned.saturating_mul(slot.stretch).min(longest))
            }
            other => other,
        }
    }

    pub fn period(&self, row: Row) -> Option<Duration> {
        match self.pace(row) {
            Pace::Every(period) => Some(period),
            _ => None,
        }
    }

    /// After real sleep, what was read before it says nothing about now.
    pub fn slept(&mut self, now: Mono) {
        for slot in &mut self.0 {
            if matches!(slot.pace, Pace::Every(_)) {
                slot.since = now;
                slot.valid_from = now;
            }
        }
    }

    /// Why a reading of this row can no longer be shown as current, or `None` if it can. `read` is
    /// the time of the reading, or `None` if there has not been one.
    ///
    /// A reading is out of date after three periods. When a period gets shorter, they are counted
    /// from that moment: the source had no chance to be faster before.
    pub fn outdated(&self, row: Row, read: Option<Mono>, now: Mono) -> Option<Why> {
        let slot = &self.0[row as usize];
        let read = read.filter(|at| *at >= slot.valid_from);
        match self.pace(row) {
            Pace::Every(period) => {
                let waiting_since = read.map_or(slot.since, |at| at.max(slot.since));
                if now.since(waiting_since) > period.saturating_mul(3) {
                    Some(Why::SourceFailed)
                } else if read.is_none() {
                    Some(Why::NotSampledYet)
                } else {
                    None
                }
            }
            Pace::OnChange => read.is_none().then_some(Why::NotSampledYet),
            Pace::Idle => {
                let just_left = slot
                    .stopped
                    .is_some_and(|stopped| now.since(stopped) <= Self::KEPT);
                (read.is_none() || !just_left).then_some(Why::NotSampledYet)
            }
            Pace::Paused => Some(Why::Paused),
        }
    }
}

/// Whether a reading is fresh enough to name an app as the cause. A fixed limit would make the name
/// come and go at the slow pace of the battery saver.
pub fn fresh_enough_to_name(age: Duration, period: Duration) -> bool {
    age <= Duration::from_secs(10).max(period * 5 / 2)
}

/// The pace of one row for everybody together.
fn pace_for(row: Row, needs: &Needs<'_>) -> Pace {
    let periods = row.periods();
    // The rules always run, so the tray always counts.
    let tray = if needs.battery_saver {
        periods.saver
    } else if quick_rule_waits(row, needs.pending) {
        periods.pending
    } else {
        periods.tray
    };
    let names = needs.pending.overlaps(row.names_from());
    let shortest = needs
        .demands
        .iter()
        .filter_map(|(consumer, demand)| wanted_by(*consumer, demand, row, needs))
        .chain(seconds(tray, names))
        .min();
    match (shortest, tray) {
        (Some(period), _) => Pace::Every(period),
        (None, Cell::Change) => Pace::OnChange,
        (None, Cell::Off) => Pace::Paused,
        (None, _) => Pace::Idle,
    }
}

/// Traffic per process comes from the service and not from the sweep. So a rule that waits only for
/// that does not make anything else faster.
fn quick_rule_waits(row: Row, pending: SignalSet) -> bool {
    match row {
        Row::Service => !pending.is_empty(),
        _ => !pending.without(SignalId::ProcNet).is_empty(),
    }
}

fn seconds(cell: Cell, names: bool) -> Option<Duration> {
    match cell {
        Cell::S(seconds) => Some(seconds),
        Cell::Name(seconds) if names => Some(seconds),
        _ => None,
    }
    .map(|seconds| Duration::from_secs(seconds.into()))
}

fn wanted_by(consumer: Consumer, demand: &Demand, row: Row, needs: &Needs<'_>) -> Option<Duration> {
    let periods = row.periods();
    let names = needs.pending.union(needs.shown).overlaps(row.names_from());
    let single = demand.signals.iter().any(|id| id.row() == row);
    let column = demand
        .columns
        .iter()
        .any(|column| column.row() == Some(row));
    let central = single || column || page_needs(demand.page, row);
    let planned = match consumer {
        // It asks for nothing: it is told what to fetch.
        Consumer::Service => None,
        Consumer::Cli | Consumer::Mcp => {
            return central.then(|| seconds(periods.page, true)).flatten();
        }
        Consumer::Widget if demand.surface == Surface::Visible => single
            .then(|| seconds(periods.other, names).or(seconds(periods.page, true)))
            .flatten(),
        Consumer::Window | Consumer::Flyout if demand.surface == Surface::Visible => {
            if central {
                seconds(periods.page, true)
            } else {
                seconds(periods.other, names)
            }
        }
        Consumer::Window | Consumer::Flyout | Consumer::Widget => None,
    }?;
    match needs.speed {
        Speed::High if matches!(row, Row::Fast | Row::Sweep) => Some(planned / 2),
        Speed::High | Speed::Normal => Some(planned),
        Speed::Low => Some(planned.max(Duration::from_secs(4))),
        // The screen stands still. The rules go on at the pace of the tray.
        Speed::Paused => None,
    }
}

/// Whether the page cannot show its main content without this row. Columns come on top.
fn page_needs(page: Page, row: Row) -> bool {
    match page {
        // A row is named after what its process is for, and only the command line says that.
        Page::Processes => {
            matches!(row, Row::Fast | Row::Sweep | Row::Windows | Row::Columns)
        }
        Page::Details => matches!(row, Row::Fast | Row::Sweep | Row::Windows),
        Page::Performance(PerfView::Cpu) => {
            matches!(row, Row::Fast | Row::Sweep | Row::Limit | Row::PagePdh)
        }
        Page::Performance(PerfView::Memory) => {
            matches!(row, Row::Fast | Row::Sweep | Row::PagePdh)
        }
        Page::Performance(PerfView::Disk(_)) => {
            matches!(row, Row::Fast | Row::Space | Row::DiskTemp)
        }
        Page::Performance(PerfView::Nic(_)) => row == Row::Net,
        Page::Performance(PerfView::Gpu(_)) => {
            matches!(row, Row::Gpu | Row::GpuProcess | Row::GpuSensors)
        }
        Page::Users => matches!(row, Row::Sweep | Row::Sessions),
        Page::MemoryMap => row == Row::Sweep,
        Page::Ports => matches!(row, Row::Ports | Row::Sweep),
        Page::Services => row == Row::Minute,
        Page::Now | Page::AppHistory | Page::Startup | Page::LookBack | Page::Settings => false,
    }
}

#[cfg(test)]
mod tests;
