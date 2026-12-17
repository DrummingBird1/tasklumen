//! Takes everything private out of a recording.

use super::names::{Alias, Names, Numbers, is_service_of_windows};
use crate::{
    model::{
        AppGroup, AppKey, AppTable, Collector, CollectorCost, GpuId, GpuSample, GroupId, NetSample,
        NicId, NicSample, Page, PageRef, PerfView, ProcId, ProcList, ProcRow, ProcSnapshot,
        Recording, RecordingHeader, RowRef, Sec, SelfCost, ServiceRow, SessionRow, Sig, Snapshot,
        Statics, SysEvent, ThermalSample, ThermalZone, Title, TopWindow, Why, WindowSample,
    },
    rules::{ActionId, Arg, Args, BarName, Device, Evidence, Finding, Picture, Proof, Verdict},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// What is left out looks as if nobody had read it.
const LEFT_OUT: Why = Why::NotSampledYet;

/// Makes copies of the snapshots that can be given to others.
///
/// Apps become "App-A", "App-B" and so on, except the parts of Windows that run on every PC.
/// Processes, windows, network adapters and graphics cards get new numbers. Titles, paths, command
/// lines, publishers, users, addresses and ports are left out. The same app has the same name in
/// the whole recording.
///
/// Times count from the start of Windows, as everywhere, because the rules have to know how long
/// ago something was. The calendar begins there too, in 1970, so nobody can see when it was.
#[derive(Debug, Default)]
pub struct Recorder {
    taken: usize,
    origin: Origin,
    names: Names,
    /// The key of each app as it was seen last, and what it is called.
    groups: HashMap<GroupId, (AppKey, Alias)>,
    processes: Numbers<ProcId>,
    windows: Numbers<isize>,
    nics: Numbers<NicId>,
    gpus: Numbers<GpuId>,
    links: Numbers<u128>,
}

/// Where the recording begins, in the numbers of this PC.
#[derive(Clone, Copy, Debug, Default)]
struct Origin {
    seq: u64,
    /// When Windows started: seconds since 1970, UTC.
    start: i64,
}

impl Origin {
    fn of(first: &Snapshot) -> Self {
        Self {
            seq: first.seq,
            start: first.unix_s - (first.at.0 / 1000) as i64,
        }
    }

    fn unix_s(self, time: i64) -> i64 {
        time.saturating_sub(self.start)
    }

    /// For the calendar clock of Windows.
    fn filetime(self, time: u64) -> u64 {
        time.saturating_add_signed(self.start.saturating_mul(-10_000_000))
    }
}

impl Recorder {
    /// Five minutes at the usual speed: enough for a problem to begin, to be found and to end.
    /// Whoever makes a recording stops when [`Self::is_full`] says so.
    pub const MOST_SNAPSHOTS: usize = 300;

    /// More than most PCs have. On a larger one, only those that use the most stay in a snapshot.
    /// The sums of the apps still count all of them.
    pub const MOST_PROCESSES: usize = 500;

    /// The first line of the recording.
    pub fn header(statics: &Statics, first: &Snapshot) -> RecordingHeader {
        RecordingHeader {
            format: Recording::FORMAT,
            os_build: statics.os_build,
            arch: statics.arch,
            ram: first.mem.read(|mem| Sig::Value(mem.total)),
            logical: statics.cpu.logical,
            caps: first.caps.clone(),
        }
    }

    pub fn is_full(&self) -> bool {
        self.taken >= Self::MOST_SNAPSHOTS
    }

    /// The same snapshot without anything private.
    pub fn anonymous(&mut self, snapshot: &Snapshot) -> Snapshot {
        if self.taken == 0 {
            self.origin = Origin::of(snapshot);
        }
        self.taken += 1;
        let origin = self.origin;
        let chosen = chosen(snapshot);
        let stays = |id: ProcId| chosen.as_ref().is_none_or(|chosen| chosen.contains(&id));
        // The apps come first, because the rest is called after them.
        let apps = part(&snapshot.apps, |apps| self.apps(apps, stays));
        // Every part is named here, so a new one does not compile before somebody decides about it.
        Snapshot {
            seq: snapshot.seq.saturating_sub(origin.seq) + 1,
            at: snapshot.at,
            unix_s: origin.unix_s(snapshot.unix_s),
            cpu: snapshot.cpu.clone(),
            mem: snapshot.mem.clone(),
            disks: snapshot.disks.clone(),
            vols: snapshot.vols.clone(),
            nics: part(&snapshot.nics, |nics| {
                nics.iter().map(|nic| self.nic(nic)).collect()
            }),
            net: part(&snapshot.net, |net| self.net(net)),
            gpus: part(&snapshot.gpus, |gpus| {
                gpus.iter().map(|gpu| self.gpu(gpu)).collect()
            }),
            power: snapshot.power.clone(),
            thermal: part(&snapshot.thermal, |thermal| self.thermal(thermal)),
            procs: part(&snapshot.procs, |procs| self.procs(procs, stays)),
            apps,
            sessions: part(&snapshot.sessions, |sessions| {
                sessions.iter().map(|row| self.session(row)).collect()
            }),
            signin: snapshot.signin.map(|time| origin.filetime(time)),
            last_start: snapshot.last_start,
            services: part(&snapshot.services, |services| {
                self.services(services, stays)
            }),
            windows: part(&snapshot.windows, |windows| {
                self.windows(windows, snapshot.procs.get(), stays)
            }),
            ports: None,
            restart_pending: snapshot.restart_pending,
            events: {
                let events = snapshot.events.iter();
                events.map(|event| self.event(*event)).collect()
            },
            caps: snapshot.caps.clone(),
            self_cost: {
                let costs = snapshot.self_cost.collectors.iter();
                SelfCost {
                    collectors: costs.map(|cost| self.cost(*cost)).collect(),
                }
            },
            verdict: {
                let verdict = snapshot.verdict.as_ref();
                verdict.map(|verdict| Arc::new(self.verdict(verdict)))
            },
        }
    }

    fn process(&mut self, id: ProcId) -> ProcId {
        ProcId {
            pid: if id.is_part_of_windows() {
                id.pid
            } else {
                // The numbers of processes are multiples of four, and 4 is Windows itself.
                4 + 4 * self.processes.of(id)
            },
            start: self.origin.filetime(id.start),
        }
    }

    fn nic_id(&mut self, id: NicId) -> NicId {
        NicId(self.nics.of(id).into())
    }

    fn gpu_id(&mut self, id: GpuId) -> GpuId {
        GpuId(self.gpus.of(id).into())
    }

    fn apps(&mut self, apps: &AppTable, stays: impl Fn(ProcId) -> bool) -> AppTable {
        let mut table = Vec::with_capacity(apps.len());
        for app in apps.iter() {
            if let Some((before, _)) = self.groups.get(&app.id) {
                self.names.app_is_also(before, &app.key);
            }
            let alias = self.names.app(&app.key);
            let known = (app.key.clone(), alias.clone());
            self.groups.insert(app.id, known);
            if !stays(app.lead) {
                continue;
            }
            let members = app.members.iter().copied().filter(|id| stays(*id));
            table.push(AppGroup {
                id: app.id,
                key: alias.key,
                kind: app.kind,
                section: app.section,
                title: title(&app.title, &alias.name),
                publisher: None,
                closable: app.closable,
                provisional: app.provisional,
                lead: self.process(app.lead),
                members: members.map(|id| self.process(id)).collect(),
                windows: vec![alias.name; app.windows.len()],
                sum: app.sum.clone(),
            });
        }
        table.into()
    }

    fn procs(&mut self, procs: &ProcSnapshot, stays: impl Fn(ProcId) -> bool) -> ProcSnapshot {
        let ended = procs.ended.iter().copied();
        let ended: Vec<ProcId> = ended.filter(|id| self.processes.has(id)).collect();
        let rows = procs.rows.iter().filter(|row| stays(row.id));
        ProcList {
            rows: rows.map(|row| self.row(row)).collect(),
            ended: ended.into_iter().map(|id| self.process(id)).collect(),
            period_ms: procs.period_ms,
            missed: procs.missed,
            disk: procs.disk,
            net: procs.net,
            gpu: procs.gpu,
        }
        .into()
    }

    fn row(&mut self, row: &ProcRow) -> ProcRow {
        let app = self.groups.get(&row.group).map(|(_, alias)| alias);
        ProcRow {
            name: self.names.program(&row.name, app),
            id: self.process(row.id),
            parent: row.parent.map(|id| self.process(id)),
            // Paths, command lines and users are in here. A command line can hold a password.
            slow: None,
            // The rest are numbers.
            ..row.clone()
        }
    }

    fn services(
        &mut self,
        services: &[ServiceRow],
        stays: impl Fn(ProcId) -> bool,
    ) -> Vec<ServiceRow> {
        let stays = |service: &&ServiceRow| {
            service.proc.is_some_and(&stays) || is_service_of_windows(&service.name)
        };
        let anonymous = |service: &ServiceRow| {
            let name = self.names.service(&service.name, service.per_user);
            ServiceRow {
                display_name: name.clone(),
                name,
                state: service.state,
                proc: service.proc.map(|id| self.process(id)),
                shared: service.shared,
                per_user: service.per_user,
                start: service.start,
                host_group: Sig::Unavailable(LEFT_OUT),
                description: Sig::Unavailable(LEFT_OUT),
            }
        };
        services.iter().filter(stays).map(anonymous).collect()
    }

    fn windows(
        &mut self,
        windows: &WindowSample,
        rows: Option<&ProcSnapshot>,
        stays: impl Fn(ProcId) -> bool,
    ) -> WindowSample {
        let mut tops = Vec::new();
        for window in windows.tops.iter().filter(|window| stays(window.id)) {
            let app = rows
                .and_then(|rows| rows.get(window.id))
                .and_then(|row| self.groups.get(&row.group))
                .map(|(_, alias)| alias.name.clone());
            tops.push(TopWindow {
                hwnd: self.windows.of(window.hwnd) as isize,
                id: self.process(window.id),
                title: app.unwrap_or_else(|| "Window".into()),
                flags: window.flags,
            });
        }
        let mut hung = windows.hung.clone();
        for window in &mut hung {
            window.id = self.process(window.id);
        }
        let mut focus = windows.focus;
        if let Some(app) = &mut focus {
            app.proc = self.process(app.proc);
        }
        WindowSample { tops, hung, focus }
    }

    fn session(&mut self, row: &SessionRow) -> SessionRow {
        SessionRow {
            id: row.id,
            state: row.state,
            own: row.own,
            user: row.user.as_ref().map(|name| self.names.person(name)),
            signin: row.signin.map(|time| self.origin.filetime(time)),
            idle: row.idle,
            client: row.client.as_ref().map(|name| self.names.computer(name)),
        }
    }

    fn nic(&mut self, nic: &NicSample) -> NicSample {
        NicSample {
            id: self.nic_id(nic.id),
            ..nic.clone()
        }
    }

    fn net(&mut self, net: &NetSample) -> NetSample {
        NetSample {
            default_if: net.default_if.map(|nic| nic.map(|id| self.nic_id(id))),
            ..net.clone()
        }
    }

    fn gpu(&mut self, gpu: &GpuSample) -> GpuSample {
        GpuSample {
            id: self.gpu_id(gpu.id),
            ..gpu.clone()
        }
    }

    fn thermal(&mut self, thermal: &ThermalSample) -> ThermalSample {
        let anonymous = |zone: &ThermalZone| ThermalZone {
            name: self.names.zone(&zone.name),
            temp: zone.temp,
        };
        ThermalSample {
            limit: thermal.limit,
            reason: thermal.reason,
            zones: thermal.zones.iter().map(anonymous).collect(),
        }
    }

    fn event(&mut self, event: SysEvent) -> SysEvent {
        SysEvent {
            unix_s: self.origin.unix_s(event.unix_s),
            link: event.link.map(|link| self.links.of(link).into()),
            ..event
        }
    }

    fn cost(&mut self, cost: CollectorCost) -> CollectorCost {
        use Collector::{Gpu, GpuProcesses, GpuSensors};
        let device = match cost.collector {
            Gpu | GpuSensors | GpuProcesses => cost.device.map(|id| self.gpu_id(GpuId(id)).0),
            _ => cost.device,
        };
        CollectorCost { device, ..cost }
    }

    fn verdict(&mut self, verdict: &Verdict) -> Verdict {
        Verdict {
            state: verdict.state,
            early: verdict.early,
            ended: verdict.ended,
            headline: verdict.headline.as_ref().map(|it| self.finding(it)),
            basis: verdict.basis,
            proof: verdict.proof.as_ref().map(|proof| self.proof(proof)),
            also: verdict.also.iter().map(|it| self.finding(it)).collect(),
            missing: verdict.missing.clone(),
            devices: verdict.devices.iter().map(|it| self.device(it)).collect(),
        }
    }

    fn finding(&mut self, finding: &Finding) -> Finding {
        let app = finding
            .subject
            .and_then(|subject| self.groups.get(&subject.group()))
            .map(|(_, alias)| alias.clone());
        let evidence = finding.evidence.iter();
        Finding {
            rule: finding.rule,
            variant: finding.variant,
            args: self.args(&finding.args),
            subject: finding.subject,
            evidence: evidence
                .map(|one| self.evidence(one, app.as_ref()))
                .collect(),
            score: finding.score,
            confidence: finding.confidence,
            slot: finding.slot,
            action: finding.action.map(|action| self.action(action)),
            since: finding.since,
        }
    }

    fn proof(&mut self, proof: &Proof) -> Proof {
        Proof {
            reason: proof.reason,
            args: self.args(&proof.args),
            second: proof.second.map(|action| self.action(action)),
            picture: self.picture(&proof.picture),
        }
    }

    /// The names of apps are in it. The rest are numbers.
    fn picture(&self, picture: &Picture) -> Picture {
        let mut picture = picture.clone();
        if let Picture::Apps { bars, .. } = &mut picture {
            for bar in bars {
                if let (BarName::App(before), Some(group)) = (&bar.name, bar.groups.first()) {
                    bar.name = BarName::App(self.title(before, *group));
                }
            }
        }
        picture
    }

    fn title(&self, before: &Title, group: GroupId) -> Title {
        let known = self.groups.get(&group).map(|(_, alias)| alias.name.clone());
        title(before, &known.unwrap_or_else(|| "App".into()))
    }

    fn device(&mut self, device: &Device) -> Device {
        Device {
            view: self.view(device.view),
            standing: device.standing,
            head: device.head,
            args: self.args(&device.args),
        }
    }

    /// No sentence has more than four values.
    fn args(&mut self, args: &Args) -> Args {
        let mut all = args.iter().map(|(name, arg)| (name, self.arg(arg)));
        match [all.next(), all.next(), all.next(), all.next()] {
            [Some(a), Some(b), Some(c), Some(d)] => [a, b, c, d].into(),
            [Some(a), Some(b), Some(c), None] => [a, b, c].into(),
            [Some(a), Some(b), ..] => [a, b].into(),
            [Some(a), ..] => [a].into(),
            [None, ..] => Args::default(),
        }
    }

    fn arg(&mut self, arg: &Arg) -> Arg {
        let Arg::App {
            group,
            key,
            title: before,
        } = arg
        else {
            return arg.clone();
        };
        let app = self.names.app(key);
        Arg::App {
            group: *group,
            title: title(before, &app.name),
            key: app.key,
        }
    }

    /// `app` is the one that the sentence is about.
    fn evidence(&mut self, evidence: &Evidence, app: Option<&Alias>) -> Evidence {
        match evidence {
            Evidence::Limit {
                signal,
                value,
                limit,
                held_s,
            } => Evidence::Limit {
                signal: *signal,
                value: self.arg(value),
                limit: self.arg(limit),
                held_s: *held_s,
            },
            Evidence::App {
                group,
                title: before,
                value,
            } => Evidence::App {
                group: *group,
                title: self.title(before, *group),
                value: self.arg(value),
            },
            Evidence::Process { id, name } => Evidence::Process {
                id: self.process(*id),
                name: self.names.program(name, app),
            },
        }
    }

    fn action(&mut self, action: ActionId) -> ActionId {
        let ActionId::OpenPage(link) = action else {
            return action;
        };
        ActionId::OpenPage(PageRef {
            page: match link.page {
                Page::Performance(view) => Page::Performance(self.view(view)),
                page => page,
            },
            sort: link.sort,
            select: link.select.map(|row| match row {
                RowRef::Process(id) => RowRef::Process(self.process(id)),
                RowRef::App(group) => RowRef::App(group),
            }),
        })
    }

    fn view(&mut self, view: PerfView) -> PerfView {
        match view {
            PerfView::Nic(id) => PerfView::Nic(self.nic_id(id)),
            PerfView::Gpu(id) => PerfView::Gpu(self.gpu_id(id)),
            PerfView::Cpu | PerfView::Memory | PerfView::Disk(_) => view,
        }
    }
}

fn part<T, U>(part: &Sec<T>, anonymous: impl FnOnce(&T) -> U) -> Sec<U> {
    Sec {
        at: part.at,
        data: part.data.as_ref().map(|data| Arc::new(anonymous(data))),
    }
}

fn title(title: &Title, name: &Arc<str>) -> Title {
    match title {
        Title::Name(_) => Title::Name(name.clone()),
        Title::ServiceHost(_) => Title::ServiceHost(name.clone()),
        Title::SharedHost(_) | Title::VirtualMachines => title.clone(),
    }
}

/// The processes that stay, on a PC with too many of them. `None`: all.
fn chosen(snapshot: &Snapshot) -> Option<HashSet<ProcId>> {
    let procs = snapshot.procs.get()?;
    let rows = &procs.rows;
    if rows.len() <= Recorder::MOST_PROCESSES {
        return None;
    }
    let lead = |id| {
        let group = procs.get(id)?.group;
        Some(snapshot.apps.get()?.group(group)?.lead)
    };
    let uses: [fn(&ProcRow) -> f32; 6] = [
        |row| row.cpu.value().map_or(0., |cpu| cpu.get()),
        |row| row.ws_private as f32,
        |row| row.io_rate.value().map_or(0., |rate| rate.read_write()),
        |row| row.disk.value().map_or(0., |rate| rate.total()),
        |row| row.net.value().map_or(0., |rate| rate.total()),
        |row| row.gpu.value().map_or(0., |gpu| gpu.load.get()),
    ];
    let orders = uses.map(|used| {
        let mut order: Vec<&ProcRow> = rows.iter().collect();
        order.sort_by(|a, b| used(b).total_cmp(&used(a)));
        order
    });
    // The first one of each order, then the second one of each, and so on.
    let by_turns = (0..rows.len()).flat_map(|place| orders.each_ref().map(|order| order[place].id));
    let mut chosen = HashSet::new();
    for id in pointed_at(snapshot).chain(by_turns) {
        if chosen.len() + 2 > Recorder::MOST_PROCESSES {
            break;
        }
        chosen.insert(id);
        // An app stays only together with the process that gives it its name.
        chosen.extend(lead(id));
    }
    Some(chosen)
}

/// The processes that another part of the snapshot speaks about.
fn pointed_at(snapshot: &Snapshot) -> impl Iterator<Item = ProcId> {
    let verdict = snapshot.verdict.as_deref();
    let findings = verdict.map(|verdict| verdict.headline.iter().chain(&verdict.also));
    let evidence = findings.into_iter().flatten().flat_map(|it| &it.evidence);
    let named = evidence.filter_map(|one| match one {
        Evidence::Process { id, .. } => Some(*id),
        _ => None,
    });
    let windows = snapshot.windows.get();
    let focus = windows
        .and_then(|windows| windows.focus)
        .map(|app| app.proc);
    let hung = windows.into_iter().flat_map(|windows| &windows.hung);
    let services = snapshot.services.get().into_iter().flatten();
    let hosts = services
        .filter(|service| is_service_of_windows(&service.name))
        .filter_map(|service| service.proc);
    named
        .chain(focus)
        .chain(hung.map(|window| window.id))
        .chain(hosts)
}
