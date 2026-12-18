//! The columns that need a handle to the process or its program file, for the rows on the screen.

use super::{manifest, names, path_filter::LocalPath};
use crate::{
    collect::{Collect, Entry},
    rounds::Turn,
    shared::{Orders, Role, Shared},
    win::{
        OrWhy, Process,
        query::{Shield, or_unknown_here},
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tasklumen_core::model::{
    Collector, Column, ColumnSet, OsContext, ProcId, ProcSlow, Row, Sig, SignalSet, Why,
    raw::{RawTick, Reading},
};
use windows::Win32::{
    Foundation::ERROR_INVALID_PARAMETER,
    System::Threading::{PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Columns,
    role: Role::Worker,
    rows: &[Row::Columns],
    signals: SignalSet::EMPTY,
    changes: &[],
    early: false,
    // It rings when other rows are on the screen. They are read at once.
    on_bell: true,
    make: &|| Box::<Columns>::default(),
};

/// Keeps open what is needed again for the same rows.
#[derive(Debug, Default)]
struct Columns {
    known: HashMap<ProcId, Known>,
    /// What was read from the program files, by their paths.
    made_for: HashMap<Arc<str>, Sig<OsContext>>,
}

#[derive(Debug)]
struct Known {
    process: Result<Process, Why>,
    /// Which columns were asked for.
    columns: ColumnSet,
    slow: Arc<ProcSlow>,
}

impl Collect for Columns {
    fn collect(&mut self, turn: &Turn<'_>) {
        let all = turn.due(Row::Columns);
        let read = || Ok(self.read(turn.orders(), all, turn.shared()));
        if let Some(Reading {
            data: Ok(columns), ..
        }) = turn.run(Collector::Columns, read)
        {
            turn.put(RawTick {
                columns,
                ..RawTick::default()
            });
        }
    }

    fn rest(&mut self) {
        *self = Self::default();
    }
}

impl Columns {
    /// Reads [`Orders::columns`] of [`Orders::rows`], and forgets everybody else. `all`: also those
    /// that were read before, because their values can change.
    fn read(
        &mut self,
        orders: &Orders,
        all: bool,
        shared: &Shared,
    ) -> Vec<(ProcId, Arc<ProcSlow>)> {
        let on_screen: HashSet<ProcId> = orders.rows.iter().copied().collect();
        self.known.retain(|id, _| on_screen.contains(id));
        if self.made_for.len() > 1000 {
            self.made_for.clear();
        }
        let mut read = Vec::new();
        for id in &orders.rows {
            let known = self.known.get(id);
            let is_new = known.is_none_or(|known| known.columns != orders.columns);
            if all || is_new {
                read.push((*id, self.one(*id, orders.columns, is_new, shared)));
            }
        }
        read
    }

    fn one(
        &mut self,
        id: ProcId,
        columns: ColumnSet,
        is_new: bool,
        shared: &Shared,
    ) -> Arc<ProcSlow> {
        let now = shared.clock.now();
        let known = self.known.entry(id).or_insert_with(|| Known {
            process: open(id).or_why(),
            columns,
            slow: Arc::new(ProcSlow::missing(now, Why::NotSampledYet)),
        });
        known.columns = columns;
        let slow = Arc::make_mut(&mut known.slow);
        slow.at = now;
        if is_new {
            let before = ProcSlow::missing(now, Why::NotSampledYet);
            *slow = before;
            once(
                slow,
                columns,
                &known.process,
                &mut self.made_for,
                id,
                shared,
            );
        }
        often(slow, columns, &known.process, id, shared);
        known.slow.clone()
    }
}

/// With all rights to ask, or with those that Windows gives for nearly every process.
fn open(id: ProcId) -> windows::core::Result<Process> {
    Process::open_same(id, PROCESS_QUERY_INFORMATION)
        .or_else(|_| Process::open_same(id, PROCESS_QUERY_LIMITED_INFORMATION))
}

/// Everything about one process. `None`: it has ended.
pub(super) fn all_about(id: ProcId, shared: &Shared) -> Option<ProcSlow> {
    let process = match open(id) {
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return None,
        process => process.or_why(),
    };
    let mut slow = ProcSlow::missing(shared.clock.now(), Why::NotSampledYet);
    let columns = ColumnSet::of(Column::ALL);
    once(
        &mut slow,
        columns,
        &process,
        &mut HashMap::new(),
        id,
        shared,
    );
    often(&mut slow, columns, &process, id, shared);
    Some(slow)
}

/// What cannot change.
fn once(
    slow: &mut ProcSlow,
    columns: ColumnSet,
    process: &Result<Process, Why>,
    made_for: &mut HashMap<Arc<str>, Sig<OsContext>>,
    id: ProcId,
    shared: &Shared,
) {
    let ask = Asking { columns, process };
    let words = |text: String| -> Arc<str> { text.into() };
    slow.command_line = ask.of(Column::CommandLine, |it| it.command_line().map(words));
    slow.uac_virtualization = ask.of(Column::UacVirtualization, |it| it.virtualization().or_why());
    slow.arch = ask.of(Column::Architecture, |it| it.architecture().or_why());
    slow.dep = ask.of(Column::Dep, |it| it.has(Shield::Dep).or_why());
    slow.cfg = ask.of(Column::Cfg, |it| {
        or_unknown_here(it.has(Shield::ControlFlowGuard))
    });
    slow.shadow_stack = ask.of(Column::ShadowStack, |it| {
        or_unknown_here(it.has(Shield::ShadowStack))
    });
    slow.dpi = ask.of(Column::DpiAwareness, |it| it.dpi().or_why());
    if columns.contains(Column::OsContext) {
        let path = shared.identity(id).and_then(|it| it.path.clone());
        slow.os_context = path.map_or(Sig::Unavailable(Why::AccessDenied), |path| {
            let read = || {
                let path = LocalPath::check(&path).map_err(|_| Why::AccessDenied)?;
                manifest::os_context(&path)
            };
            *made_for
                .entry(path.clone())
                .or_insert_with(|| read().into())
        });
    }
}

/// What can change, or what comes from others who may not have read it yet.
fn often(
    slow: &mut ProcSlow,
    columns: ColumnSet,
    process: &Result<Process, Why>,
    id: ProcId,
    shared: &Shared,
) {
    let ask = Asking { columns, process };
    slow.gdi_objects = ask.of(Column::GdiObjects, |it| it.gdi_objects().or_why());
    slow.user_objects = ask.of(Column::UserObjects, |it| it.user_objects().or_why());
    slow.throttled = match columns.contains(Column::Status) {
        true => ask.of(Column::Status, |it| it.is_throttled().or_why()),
        false => ask.of(Column::PowerThrottling, |it| it.is_throttled().or_why()),
    };
    if slow.user.value().is_none() {
        slow.user = ask
            .of(Column::User, |it| it.account().or_why())
            .and_then(|account| names::name_of(&account.user));
    }
    if let Some(identity) = shared.identity(id) {
        // Who made a file without a path, or with nothing in it, stays unknown.
        let known = |words: &Option<Arc<str>>| match words {
            Some(words) => Sig::Value(words.clone()),
            None if identity.path.is_none() => Sig::Unavailable(Why::AccessDenied),
            None => Sig::Unavailable(Why::NotSupported),
        };
        slow.path = known(&identity.path);
        slow.description = known(&identity.description);
        slow.publisher = known(&identity.company);
        slow.elevated = identity.elevated;
    }
}

struct Asking<'a> {
    columns: ColumnSet,
    process: &'a Result<Process, Why>,
}

impl Asking<'_> {
    fn of<T>(&self, column: Column, ask: impl FnOnce(&Process) -> Result<T, Why>) -> Sig<T> {
        if !self.columns.contains(column) {
            return Sig::Unavailable(Why::NotSampledYet);
        }
        self.process
            .as_ref()
            .map_err(|why| *why)
            .and_then(ask)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{Clock, own_process};
    use tasklumen_core::model::{Arch, Speed, Statics};

    fn shared() -> Shared {
        let statics = Statics::at_start(26_100, 0, Arch::X64, 4);
        Shared::new(Clock::Windows, statics, Speed::Normal).unwrap()
    }

    #[test]
    fn only_what_is_shown_is_read_and_only_once() {
        let shared = shared();
        let own = own_process().unwrap();
        let orders = |columns: &[Column], rows| Orders {
            rows,
            columns: ColumnSet::of(columns),
            ..(*shared.orders()).clone()
        };
        let mut columns = Columns::default();
        let first = orders(&[Column::CommandLine], vec![own]);
        let read = columns.read(&first, false, &shared);
        let [(id, slow)] = read.as_slice() else {
            panic!("{read:?}");
        };
        assert_eq!(*id, own);
        assert!(slow.command_line.value().is_some());
        assert_eq!(slow.dpi, Sig::Unavailable(Why::NotSampledYet));
        assert!(columns.read(&first, false, &shared).is_empty());
        assert_eq!(columns.read(&first, true, &shared).len(), 1);
        // Another column is shown now.
        let second = orders(&[Column::DpiAwareness], vec![own]);
        let read = columns.read(&second, false, &shared);
        assert!(read[0].1.dpi.value().is_some());
        assert!(columns.read(&orders(&[], vec![]), true, &shared).is_empty());
        assert!(columns.known.is_empty());
    }

    #[test]
    fn everything_about_this_process_is_known() {
        let shared = shared();
        let own = own_process().unwrap();
        let slow = all_about(own, &shared).unwrap();
        let name = std::env::var("USERNAME").unwrap();
        assert!(slow.user.value().unwrap().eq_ignore_ascii_case(&name));
        assert!(slow.gdi_objects.value().is_some() && slow.throttled.value().is_some());
        assert_eq!(slow.dep, Sig::Value(true));
        assert!(slow.uac_virtualization.value().is_some());
        let other = ProcId {
            start: own.start + 1,
            ..own
        };
        assert!(all_about(other, &shared).is_none());
    }
}
