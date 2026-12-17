//! Plays a scenario. It reads the simulated PC when the timetable says so, and sends the readings
//! the same way as those of a real one.

use super::{
    catalog::PROFILE,
    collect::{Moment, Reader},
    scenario::Scenario,
    world::{SESSION, World},
};
use crate::{
    derive::{Deriver, Facts},
    model::{
        Consumer, Demand, Mono, Needs, PowerMode, ProcId, Row, SignalSet, Snapshot, Speed,
        Timetable, raw::RawTick,
    },
    rules::{Engine, Frame, Thresholds},
};
use std::sync::Arc;

/// Every period is a multiple of this, so all readings lie on one grid. Whoever pumps too late
/// misses a reading, and the next one is on time again.
const GRID_MS: u64 = 500;

#[derive(Debug)]
pub(super) struct Play {
    pub(super) world: World,
    reader: Reader,
    deriver: Deriver,
    engine: Engine,
    table: Timetable,
    /// The time of the PC at which the story began.
    begins: Mono,
    /// The time of the newest reading.
    at: Option<Mono>,
    stage: Stage,
    /// When each row was read last: milliseconds of the story, on the grid.
    read: [Option<u64>; Row::ALL.len()],
    /// What the verdict on the screen takes the names of apps from.
    shown: SignalSet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Nothing is there to compare a counter with: at the start, and after sleep.
    New,
    /// The first reading is there. The second one follows soon, because a load needs two.
    Second(Mono),
    Running,
}

/// Who wants what.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wishes<'a> {
    pub(super) demands: &'a [(Consumer, Demand)],
    pub(super) speed: Speed,
}

impl Play {
    /// The story begins now.
    pub(super) fn new(scenario: &Scenario, seed: u64, start: i64, now: Mono) -> Self {
        let world = World::new(
            scenario.pc.clone(),
            scenario.steps.clone(),
            seed,
            start,
            now,
        );
        Self {
            deriver: Deriver::new(facts(&world)),
            world,
            reader: Reader::default(),
            engine: Engine::new(Thresholds::default()),
            table: Timetable::at_start(now),
            begins: now,
            at: None,
            stage: Stage::New,
            read: [None; Row::ALL.len()],
            shown: SignalSet::EMPTY,
        }
    }

    /// The next snapshot, if it is time for one.
    pub(super) fn go_on(&mut self, now: Mono, wishes: Wishes<'_>) -> Option<Snapshot> {
        let tick = self.read(now, wishes)?;
        let mut snapshot = self.deriver.tick(now, &tick, &self.table);
        let verdict = self.engine.tick(&Frame::from(&snapshot));
        self.shown = verdict.names_from();
        snapshot.verdict = Some(Arc::new(verdict));
        Some(snapshot)
    }

    /// What the collectors read now. `None` if nothing is due.
    pub(super) fn read(&mut self, now: Mono, wishes: Wishes<'_>) -> Option<RawTick> {
        if self.at.is_some_and(|at| now <= at) {
            return None;
        }
        let at = Moment {
            now,
            story_ms: now.since(self.begins).as_millis() as u64,
        };
        let slept = self.world.go_to(at.story_ms / 1000);
        if slept {
            self.stage = Stage::New;
            self.read = [None; Row::ALL.len()];
            self.deriver.slept();
            self.table.slept(now);
            self.engine.resumed(now);
        }
        if self.world.now.asleep {
            return None;
        }
        let mut tick = RawTick {
            filetime: self.world.clock(at.story_ms),
            ..RawTick::default()
        };
        match self.stage {
            Stage::New => {
                self.reader.read_once(&self.world, at, &mut tick);
                let first = [
                    Row::Fast,
                    Row::Sweep,
                    Row::Windows,
                    Row::Net,
                    Row::Gpu,
                    Row::Space,
                ];
                for row in first {
                    self.reader
                        .read(row, &self.world, at, wishes.demands, &mut tick);
                }
                self.stage = Stage::Second(now);
            }
            Stage::Second(first) if now.since(first) < Timetable::SECOND_READING => return None,
            Stage::Second(_) | Stage::Running => {
                self.plan(now, wishes);
                let due = self.due(at);
                if due.is_empty() {
                    return None;
                }
                for row in due {
                    self.reader
                        .read(row, &self.world, at, wishes.demands, &mut tick);
                }
                if self.stage != Stage::Running {
                    self.reader.read_when_settled(&self.world, at, &mut tick);
                }
                self.reader.read_reports(&self.world, at, &mut tick);
                self.stage = Stage::Running;
            }
        }
        self.reader.hide(&self.world, &mut tick);
        self.at = Some(now);
        Some(tick)
    }

    fn plan(&mut self, now: Mono, wishes: Wishes<'_>) {
        let needs = Needs {
            demands: wishes.demands,
            speed: wishes.speed,
            battery_saver: self.world.power_mode() == PowerMode::Saver,
            pending: self.engine.needs(),
            shown: self.shown,
        };
        self.table.plan(now, &needs);
    }

    /// The rows whose time has come.
    fn due(&mut self, at: Moment) -> Vec<Row> {
        let grid = at.story_ms / GRID_MS * GRID_MS;
        let mut due = Vec::new();
        for row in Row::ALL {
            let Some(period) = self.table.period(*row) else {
                continue;
            };
            let read = &mut self.read[*row as usize];
            if read.is_none_or(|read| u128::from(grid - read) >= period.as_millis()) {
                *read = Some(grid);
                due.push(*row);
            }
        }
        due
    }

    /// Other processes are on the screen now, so their columns are read without waiting.
    pub(super) fn rows_changed(&mut self) {
        self.read[Row::Columns as usize] = None;
    }

    /// The user pressed "It still feels slow".
    pub(super) fn user_says_slow(&mut self) {
        if let Some(at) = self.at {
            self.engine.user_says_slow(at);
        }
    }

    /// The time of the newest reading.
    pub(super) fn at(&self) -> Option<Mono> {
        self.at
    }

    pub(super) fn now(&self) -> Mono {
        self.at.unwrap_or(self.begins)
    }
}

fn facts(world: &World) -> Facts {
    let shared = [
        r"C:\Program Files",
        r"C:\Program Files (x86)",
        r"C:\Program Files\WindowsApps",
        r"C:\ProgramData",
    ];
    let personal = [
        "",
        r"\Desktop",
        r"\Documents",
        r"\Downloads",
        r"\AppData\Local",
        r"\AppData\Local\Programs",
        r"\AppData\Roaming",
    ];
    let personal = personal
        .iter()
        .map(|folder| format!("{PROFILE}{folder}").into());
    Facts {
        own: world.tasklumen().unwrap_or(ProcId { pid: 0, start: 0 }),
        session: SESSION,
        system_root: r"C:\Windows".into(),
        shared_folders: shared.into_iter().map(Into::into).chain(personal).collect(),
    }
}
