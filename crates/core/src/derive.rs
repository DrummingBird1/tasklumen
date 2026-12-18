//! Makes a [`Snapshot`] out of what the collectors read.
//!
//! All arithmetic with measurements is in here: differences of counters, shares, rates, the age of
//! a reading. The numbers come in at different times, because every source has a period of its own.

mod counters;
mod disks;
mod focus;
mod graphics;
mod held;
mod network;
mod processes;
mod reports;
mod system;
mod tables;
mod windows;

#[cfg(test)]
pub(crate) mod tests;

use crate::{
    group::{Grouper, Known},
    model::{
        AppTable, Caps, FocusApp, Mono, ProcId, Row, Snapshot, Timetable, Why,
        raw::{RawTick, Reading},
        unix_seconds,
    },
};
use disks::Disks;
use focus::{Focus, Who};
use graphics::Graphics;
use held::{Held, Moment};
use network::Network;
use processes::{Draft, Processes};
use reports::Reports;
use std::sync::Arc;
use system::System;
use tables::Tables;
use windows::Windows;

pub(crate) use tables::Hosts;
pub use tables::port_rows;

/// There is nothing yet to compare a reading with, or no reading at all.
const NOT_YET: Why = Why::NotSampledYet;

/// What the deriver has to know about this PC. It does not change while the program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Tasklumen itself.
    pub own: ProcId,
    /// The session in which it runs.
    pub session: u32,
    /// The folder of Windows, such as `C:\Windows`.
    pub system_root: Arc<str>,
    /// Folders that programs of different makers share, such as the one for programs and the
    /// desktop. Two programs do not belong together only because both lie in one of them.
    pub shared_folders: Vec<Arc<str>>,
}

/// Keeps the last reading of every source, and what is needed to compare it with the next one.
#[derive(Debug)]
pub struct Deriver {
    seq: u64,
    facts: Facts,
    system: System,
    disks: Disks,
    network: Network,
    graphics: Graphics,
    processes: Processes,
    windows: Windows,
    focus: Focus,
    tables: Tables,
    reports: Reports,
    grouper: Grouper,
    apps: Held<Arc<AppTable>>,
}

impl Deriver {
    pub fn new(facts: Facts) -> Self {
        Self {
            seq: 0,
            system: System::new(),
            disks: Disks::new(),
            network: Network::new(),
            graphics: Graphics::new(),
            processes: Processes::new(),
            windows: Windows::new(),
            focus: Focus::new(),
            tables: Tables::new(),
            reports: Reports::new(),
            grouper: Grouper::new(facts.clone()),
            apps: Held::new(Row::Sweep),
            facts,
        }
    }

    /// Makes the next snapshot. `now` is the moment at which the collectors began, `raw` holds what
    /// came in since the last call, and `table` says how old a reading may be.
    pub fn tick(&mut self, now: Mono, raw: &RawTick, table: &Timetable) -> Snapshot {
        self.seq += 1;
        let moment = Moment {
            now,
            filetime: raw.filetime,
            table,
        };
        self.system.take(raw);
        self.disks.take(raw);
        self.network.take(raw);
        self.graphics.take(raw);
        let draft = self.processes.take(raw, moment);
        // These name processes by their numbers, so they need the new list.
        self.windows.take(raw, self.processes.running(), moment);
        self.tables.take(raw, self.processes.running(), moment);
        self.reports.take(raw, moment, self.processes.last_start());
        if let Some(draft) = draft {
            self.group(draft, moment);
        } else if let Some(Reading { at, data: Err(why) }) = &raw.procs {
            self.apps.keep(*at, Err(*why));
        }
        let focus = self.look_for_focus(raw, moment);
        self.snapshot(moment, focus)
    }

    /// The PC slept. A rate over that time would mean nothing, so the next reading of each counter
    /// is the first one again.
    pub fn slept(&mut self) {
        self.system.slept();
        self.disks.slept();
        self.network.slept();
        self.graphics.slept();
        self.processes.slept();
        self.windows.slept();
    }

    /// Finishes a new list of processes, and makes the list of apps from it.
    fn group(&mut self, mut draft: Draft, moment: Moment<'_>) {
        self.grouper.update(&known(
            &draft,
            &self.processes,
            &self.tables,
            &self.windows,
            moment,
        ));
        self.processes.complete(
            &mut draft,
            moment,
            self.system.performance(moment),
            |id| self.windows.is_hung(moment, id),
            |id| self.grouper.group_of(id),
        );
        let engines = self.processes.engines();
        let apps = self.grouper.table(
            &known(&draft, &self.processes, &self.tables, &self.windows, moment),
            |rows| engines.of_group(moment, rows),
        );
        self.apps.keep(draft.at, Ok(Arc::new(apps)));
        self.processes.publish(draft);
    }

    fn look_for_focus(&mut self, raw: &RawTick, moment: Moment<'_>) -> Option<FocusApp> {
        let who = Who {
            facts: &self.facts,
            running: self.processes.running(),
            identities: self.processes.identities(),
            group_of: |id| self.grouper.group_of(id),
        };
        self.focus.take(raw, &who, moment);
        self.focus.app(&who, moment)
    }

    fn snapshot(&mut self, moment: Moment<'_>, focus: Option<FocusApp>) -> Snapshot {
        let running = self.processes.running();
        let group_of = |id| self.grouper.group_of(id);
        let program = focus.and_then(|app| self.processes.identities().get(&app.proc));
        let drive = program.and_then(|program| drive_of(program.path.as_deref()?));
        Snapshot {
            seq: self.seq,
            at: moment.now,
            unix_s: unix_seconds(moment.filetime),
            cpu: self.system.cpu(moment, &self.processes),
            mem: self.system.mem(moment, &self.processes),
            disks: self.disks.disks(moment, drive),
            vols: self.disks.volumes(moment),
            nics: self.network.adapters(moment),
            net: self.network.net(moment),
            gpus: self.graphics.section(moment),
            power: self.system.power(moment),
            thermal: self.system.thermal(moment),
            procs: self.processes.section(moment),
            apps: self.apps.section(moment),
            sessions: self.tables.sessions_section(moment),
            signin: self.tables.signin(moment),
            last_start: self.processes.last_start(),
            services: self.tables.services_section(moment),
            windows: self.windows.section(moment, running, group_of, focus),
            ports: self.tables.ports_section(moment),
            restart_pending: self.tables.restart_pending(moment),
            events: self.reports.events(),
            caps: Caps {
                disk_counters: self.processes.self_test(moment),
                service: self.processes.service(),
                closed_events: self.reports.closed_events(),
            },
            self_cost: self.reports.self_cost(),
            verdict: None,
        }
    }
}

fn known<'a>(
    draft: &'a Draft,
    processes: &'a Processes,
    tables: &'a Tables,
    windows: &'a Windows,
    moment: Moment<'_>,
) -> Known<'a> {
    Known {
        at: draft.at,
        procs: &draft.list.rows,
        ended: &draft.list.ended,
        identities: processes.identities(),
        services: tables.services(moment),
        windows: windows.tops(moment),
        security: tables.security(),
    }
}

/// The letter of the drive on which a file lies.
fn drive_of(path: &str) -> Option<char> {
    let mut start = path.chars();
    let letter = start.next().filter(char::is_ascii_alphabetic)?;
    (start.next() == Some(':')).then_some(letter)
}
