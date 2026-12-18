//! Which processes are Windows Update and Windows Security, and what they do.
//!
//! The list of the services says it. The name of a file alone never does, because every program can
//! have it.

use crate::model::{GroupId, ProcId, ProcRow, ProcSnapshot, ServiceRow};

/// Installs the updates. It is no service itself, but a service starts it.
const WORKER: &str = "TiWorker.exe";

/// The service that starts it.
const STARTER: &str = "DcomLaunch";

/// The default is: nobody can tell.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WindowsParts {
    pub(super) update: Part,
    pub(super) security: Part,
}

/// `None` in all of them: nobody can tell what it does.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Part {
    /// Of the whole processor.
    pub(super) cpu: Option<Work>,
    /// The same without work below normal priority.
    pub(super) load: Option<Work>,
    /// Bytes per second that it asks Windows to read and write.
    pub(super) io: Option<Work>,
    /// Bytes per second that really go to the disks and come from them.
    pub(super) disk: Option<Work>,
    /// The processes list shows it as these groups.
    pub(super) groups: [Option<GroupId>; 4],
    /// Some of it runs in one process together with other services. That work is not counted here,
    /// because it can be theirs.
    pub(super) shared: bool,
    /// The same for those processes.
    pub(super) shared_by: [Option<GroupId>; 3],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Work {
    pub(super) amount: f64,
    /// Most of it comes from a process that is known only by its name and by who started it.
    pub(super) likely: bool,
}

impl WindowsParts {
    pub(super) fn find(procs: &ProcSnapshot, services: Option<&Vec<ServiceRow>>) -> Self {
        let Some(services) = services else {
            return Self::default();
        };
        let update = ["wuauserv", "UsoSvc", "TrustedInstaller"];
        Self {
            update: Part::of(procs, services, &update, &workers(procs, services)),
            security: Part::of(procs, services, &["WinDefend"], &[]),
        }
    }
}

impl Part {
    fn of(
        procs: &ProcSnapshot,
        services: &[ServiceRow],
        names: &[&str],
        helpers: &[&ProcRow],
    ) -> Self {
        let mine = |service: &ServiceRow| names.iter().any(|name| is(service, name));
        let mut hosts: Vec<ProcId> = services
            .iter()
            .filter(|service| mine(service))
            .filter_map(|service| service.proc)
            .collect();
        hosts.sort_unstable();
        hosts.dedup();
        let alone = |id: ProcId| {
            let mut inside = services.iter().filter(|service| service.proc == Some(id));
            inside.all(mine)
        };
        let shared = !hosts.iter().all(|id| alone(*id));
        let mut shared_by = [None; 3];
        let others = hosts.iter().filter(|id| !alone(**id));
        for (place, id) in shared_by.iter_mut().zip(others) {
            *place = procs.get(*id).map(|row| row.group);
        }
        let rows: Vec<&ProcRow> = hosts
            .into_iter()
            .filter(|id| alone(*id))
            .filter_map(|id| procs.get(id))
            .collect();
        let mut found: Vec<GroupId> = rows.iter().chain(helpers).map(|row| row.group).collect();
        found.sort_unstable();
        found.dedup();
        let mut groups = [None; 4];
        for (place, group) in groups.iter_mut().zip(found) {
            *place = Some(group);
        }
        Self {
            groups,
            cpu: Work::of(&rows, helpers, |row| Some(row.cpu.value()?.get().into())),
            load: Work::of(&rows, helpers, load),
            io: Work::of(&rows, helpers, io),
            disk: Work::of(&rows, helpers, |row| Some(row.disk.value()?.total().into())),
            shared,
            shared_by,
        }
    }

    /// What it does cannot be told, or not for all of it.
    pub(super) fn is_unknown(&self) -> bool {
        self.shared || (self.load.is_none() && self.io.is_none())
    }
}

impl Work {
    /// Without any process it is nothing. With processes of which no one could be read, nobody can
    /// tell.
    fn of(
        certain: &[&ProcRow],
        helpers: &[&ProcRow],
        what: fn(&ProcRow) -> Option<f64>,
    ) -> Option<Self> {
        let sum = |rows: &[&ProcRow]| rows.iter().filter_map(|row| what(row)).sum::<f64>();
        let mut all = certain.iter().chain(helpers);
        let readable = certain.len() + helpers.len() == 0 || all.any(|row| what(row).is_some());
        let (certain, helpers) = (sum(certain), sum(helpers));
        readable.then_some(Self {
            amount: certain + helpers,
            likely: helpers > certain,
        })
    }
}

/// Work below normal priority gives way to everything else, so it slows nothing down.
pub(super) fn load(row: &ProcRow) -> Option<f64> {
    const NORMAL_PRIORITY: i8 = 8;
    let cpu = row.cpu.value()?.get();
    Some(if row.priority < NORMAL_PRIORITY {
        0.
    } else {
        f64::from(cpu)
    })
}

pub(super) fn io(row: &ProcRow) -> Option<f64> {
    let rate = row.io_rate.value()?;
    Some(f64::from(rate.read_write()))
}

fn workers<'a>(procs: &'a ProcSnapshot, services: &[ServiceRow]) -> Vec<&'a ProcRow> {
    let starter = services.iter().find(|service| is(service, STARTER));
    let Some(starter) = starter.and_then(|service| service.proc) else {
        return Vec::new();
    };
    let is_worker = |row: &&ProcRow| {
        row.session == 0
            && row.parent == Some(starter)
            && starter.start <= row.id.start
            && row.name.eq_ignore_ascii_case(WORKER)
    };
    procs.rows.iter().filter(is_worker).collect()
}

fn is(service: &ServiceRow, name: &str) -> bool {
    service.name.eq_ignore_ascii_case(name)
}
