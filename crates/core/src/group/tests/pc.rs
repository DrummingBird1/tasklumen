//! A small PC on which programs start, show windows and end.

use super::{super::*, OWN};
use crate::{
    derive::tests::{identity, row},
    model::{AppGroup, AppTable, ServiceState, Sum, Why, WindowFlags},
};

pub(super) struct Pc {
    grouper: Grouper,
    rows: Vec<ProcRow>,
    ended: Vec<ProcId>,
    pub(super) identities: HashMap<ProcId, Arc<Identity>>,
    pub(super) services: Sig<(Mono, Vec<ServiceRow>)>,
    pub(super) windows: Sig<(Mono, Vec<(ProcId, RawTopWindow)>)>,
    pub(super) security: SecurityList,
    second: u64,
}

impl Pc {
    /// Everything is known, and no program runs.
    pub(super) fn new() -> Self {
        let facts = Facts {
            own: OWN,
            session: 1,
            system_root: r"C:\Windows".into(),
            shared_folders: vec![r"C:\Program Files".into(), r"C:\Users\x\Desktop\".into()],
        };
        Self {
            grouper: Grouper::new(facts),
            rows: Vec::new(),
            ended: Vec::new(),
            identities: HashMap::new(),
            services: Sig::Value((Mono(0), Vec::new())),
            windows: Sig::Value((Mono(0), Vec::new())),
            security: SecurityList::default(),
            second: 0,
        }
    }

    /// Starts a program. A higher number is always younger here.
    pub(super) fn start(&mut self, pid: u32, parent: Option<u32>, path: &str) -> ProcId {
        self.start_unknown(pid, parent, path.rsplit('\\').next().unwrap());
        self.identify(pid, |identity| identity.path = Some(path.into()));
        self.id(pid)
    }

    /// Nobody has looked at this one yet.
    pub(super) fn start_unknown(&mut self, pid: u32, parent: Option<u32>, name: &str) {
        let parent = parent.map(|parent| self.id(parent));
        let id = ProcId {
            pid,
            start: pid.into(),
        };
        self.rows.push(ProcRow {
            parent,
            name: name.into(),
            ..row(id)
        });
    }

    pub(super) fn identify(&mut self, pid: u32, change: impl FnOnce(&mut Identity)) {
        let id = self.id(pid);
        let mut identity = match self.identities.remove(&id) {
            Some(identity) => Arc::unwrap_or_clone(identity),
            None => identity(None),
        };
        change(&mut identity);
        self.identities.insert(id, Arc::new(identity));
    }

    fn id(&self, pid: u32) -> ProcId {
        self.rows.iter().find(|row| row.id.pid == pid).unwrap().id
    }

    pub(super) fn row(&mut self, pid: u32) -> &mut ProcRow {
        self.rows.iter_mut().find(|row| row.id.pid == pid).unwrap()
    }

    pub(super) fn end(&mut self, pid: u32) {
        let id = self.id(pid);
        self.rows.retain(|row| row.id != id);
        self.identities.remove(&id);
        self.ended.push(id);
    }

    /// Reads the windows again: these processes have one each.
    pub(super) fn show(&mut self, windows: &[(u32, Option<&str>)]) {
        let window = |(pid, app_id): &(u32, Option<&str>)| {
            let top = RawTopWindow {
                hwnd: *pid as isize,
                pid: *pid,
                title: format!("Window {pid}").into(),
                flags: WindowFlags::default(),
                app_id: app_id.map(Into::into),
            };
            (self.id(*pid), top)
        };
        let windows = windows.iter().map(window).collect();
        self.second += 1;
        self.windows = Sig::Value((Mono(self.second), windows));
    }

    /// Reads the services again: `(name, process, its group of service hosts)`.
    pub(super) fn serve(&mut self, services: &[(&str, u32, Option<&str>)]) {
        let service = |(name, pid, host_group): &(&str, u32, Option<&str>)| ServiceRow {
            name: (*name).into(),
            display_name: format!("The {name}").into(),
            state: ServiceState::Running,
            proc: Some(self.id(*pid)),
            shared: host_group.is_some(),
            per_user: name.contains('_'),
            start: Sig::Unavailable(Why::AccessDenied),
            host_group: Sig::from_option(host_group.map(Into::into), Why::NotSupported),
            description: Sig::Unavailable(Why::NotSupported),
        };
        let services = services.iter().map(service).collect();
        self.second += 1;
        self.services = Sig::Value((Mono(self.second), services));
    }

    pub(super) fn look(&mut self) -> AppTable {
        self.second += 1;
        let known = Known {
            at: Mono(self.second),
            procs: &self.rows,
            ended: &self.ended,
            identities: &self.identities,
            services: match &self.services {
                Sig::Value((read, services)) => Sig::Value((*read, &services[..])),
                Sig::Unavailable(why) => Sig::Unavailable(*why),
            },
            windows: match &self.windows {
                Sig::Value((read, windows)) => Sig::Value((*read, &windows[..])),
                Sig::Unavailable(why) => Sig::Unavailable(*why),
            },
            security: Some(&self.security),
        };
        self.grouper.update(&known);
        let no_gpu = |_: &[&ProcRow]| Sum::of([], |one, _| one);
        let table = self.grouper.table(&known, no_gpu);
        self.ended.clear();
        // Whatever happens, everybody is in one group, and knows in which.
        let members: Vec<_> = table.iter().flat_map(|group| &group.members).collect();
        assert_eq!(members.len(), self.rows.len());
        for group in table.iter() {
            assert_eq!(group.lead, group.members[0]);
            for id in &group.members {
                assert_eq!(self.grouper.group_of(*id), Some(group.id));
            }
        }
        table
    }

    /// The numbers of the processes, group by group.
    pub(super) fn groups(&mut self) -> Vec<Vec<u32>> {
        let table = self.look();
        assert!(table.iter().all(|group| !group.provisional));
        let pids = |group: &AppGroup| group.members.iter().map(|id| id.pid).collect();
        table.iter().map(pids).collect()
    }
}

pub(super) fn group(table: &AppTable, pid: u32) -> &AppGroup {
    let with = |group: &&AppGroup| group.members.iter().any(|id| id.pid == pid);
    table.iter().find(with).unwrap()
}
