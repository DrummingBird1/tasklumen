//! Who runs on the simulated PC, and who comes and goes.

use super::{Account, Act, Card, Counter, Doing, Process, TICKS_PER_S, Unit, World, usual_memory};

use crate::{
    model::{ProcClass, ProcId},
    sim::{
        catalog::{
            APPS, App, Habit, Home, Host, PROFILE, Part, SERVICES, SYSTEM, SYSTEM32, Service, Side,
            SystemPart, TASKLUMEN,
        },
        pc::GIB,
    },
};
use std::{collections::BTreeMap, iter, sync::Arc};

/// The session of the person at the PC.
pub(in crate::sim) const SESSION: u32 = 1;

/// The session of somebody else who is signed in too.
pub(in crate::sim) const OTHER_SESSION: u32 = 2;

const COMPANY: &str = "Microsoft Corporation";

/// A process that is about to start.
struct Newborn {
    unit: usize,
    parent: u32,
    session: u32,
    class: ProcClass,
    priority: i8,
    weight: u16,
    works: bool,
    mib: u16,
    threads: u16,
    handles: u16,
    /// As Windows counts.
    born: u64,
}

impl World {
    /// Windows as it is after somebody has signed in.
    pub(super) fn start_windows(&mut self) {
        let begins = self.first_filetime();
        let up = self.begins.0 * 10_000;
        let boot = begins - up.min(begins);
        // A story that begins too early for its PC is squeezed together, so that nothing is older
        // than Windows.
        let planned = self.pc.up_s * TICKS_PER_S;
        let signed_in_ago = if up < planned {
            (self.pc.signed_in_s as f64 / self.pc.up_s as f64 * up as f64) as u64
        } else {
            self.pc.signed_in_s * TICKS_PER_S
        };
        self.signed_in = begins - signed_in_ago;

        let is_service = |name: &str| SERVICES.iter().any(|service| service.name == name);
        let here = |part: &&SystemPart| {
            part.side == Side::Windows && part.runs && part.from_build <= self.pc.build
        };
        let (late, early): (Vec<&SystemPart>, Vec<_>) = SYSTEM
            .iter()
            .filter(here)
            .partition(|part| is_service(part.parent));
        // All of Windows is there within a tenth of the time before the sign-in.
        let step = (self.signed_in - boot) / 1200;
        let mut born = boot;
        for part in early {
            born += step;
            self.start_part(part, 0, born);
        }
        for (group, services) in self.hosts(false) {
            born += step;
            self.start_host(&group, &services, 0, born);
        }
        for part in late {
            born += step;
            self.start_part(part, 0, born);
        }
        self.sign_in(SESSION, self.signed_in);
    }

    /// Everything that Windows starts for a person.
    fn sign_in(&mut self, session: u32, at: u64) {
        let mut born = at;
        // 20 ms between two of them.
        let step = 200_000;
        for part in SYSTEM {
            if part.side != Side::Windows && part.runs && part.from_build <= self.pc.build {
                born += step;
                self.start_part(part, session, born);
            }
        }
        for (group, services) in self.hosts(true) {
            born += step;
            self.start_host(&group, &services, session, born);
        }
    }

    /// The processes that host services: their group, and who is in them.
    fn hosts(&self, personal: bool) -> Vec<(String, Vec<&'static Service>)> {
        // With little memory, Windows puts all services of a group into one process.
        let crowded = self.pc.memory <= 3 * GIB + GIB / 2;
        let mut together: BTreeMap<String, Vec<&'static Service>> = BTreeMap::new();
        for service in SERVICES {
            let (group, alone) = match service.host {
                Host::Alone(group) if !personal => (group, !crowded),
                Host::Together(group) if !personal => (group, false),
                Host::Person(group) if personal => (group, !crowded),
                _ => continue,
            };
            let absent = service.name == "WlanSvc" && !self.pc.wireless;
            if !service.runs || absent {
                continue;
            }
            let key = if alone {
                format!("{group} -s {}", service.name)
            } else {
                group.to_owned()
            };
            together.entry(key).or_default().push(service);
        }
        together.into_iter().collect()
    }

    fn start_host(&mut self, group: &str, services: &[&'static Service], session: u32, born: u64) {
        let account = match group {
            _ if session == OTHER_SESSION => Account::OtherPerson,
            _ if session == SESSION => Account::Person,
            _ if group.starts_with("LocalService") => Account::LocalService,
            _ if group.starts_with("NetworkService") || group.starts_with("RPCSS") => {
                Account::NetworkService
            }
            _ => Account::System,
        };
        let path = format!(r"{SYSTEM32}\svchost.exe");
        let unit = self.unit(services[0].name, None, HOST_HABIT, session, false);
        let card = Card {
            file: "svchost.exe".into(),
            command_line: format!("{path} -k {group}").into(),
            path: Some(path.into()),
            about: "Host Process for Windows Services".into(),
            publisher: COMPANY.into(),
            package: None,
            app_id: None,
            account,
            elevated: account == Account::System,
            core: false,
            critical: group == "DcomLaunch -p",
            protected: false,
            services: services.iter().map(|service| service.name).collect(),
        };
        let mib = 2 + services.iter().map(|service| service.mib).sum::<u16>();
        let newborn = Newborn {
            unit,
            parent: self.pid_of("services.exe", 0).unwrap_or_default(),
            session,
            class: ProcClass::Program,
            priority: 8,
            weight: 1,
            works: true,
            mib,
            threads: 5 + services.len() as u16 * 4,
            handles: 160 + mib * 9,
            born,
        };
        self.start(newborn, card);
    }

    fn start_part(&mut self, part: &SystemPart, session: u32, born: u64) {
        let unit = self.unit(part.file, None, part.habit, session, part.sleeps);
        let account = match part.side {
            Side::Person if session == SESSION => Account::Person,
            Side::Person => Account::OtherPerson,
            Side::Session if part.file != "csrss.exe" && part.file != "winlogon.exe" => {
                Account::Session
            }
            _ => Account::System,
        };
        let path = format!(r"{}\{}", part.folder, part.file);
        let program = part.class == ProcClass::Program;
        let command_line = match part.args {
            "" => path.clone(),
            // This one is started without its path.
            args if args.starts_with('"') => args.to_owned(),
            args => format!("{path} {args}"),
        };
        let card = Arc::new(Card {
            file: part.file.into(),
            path: program.then(|| path.into()),
            command_line: if program { command_line } else { String::new() }.into(),
            about: part.about.into(),
            publisher: if program { COMPANY } else { "" }.into(),
            package: part
                .package
                .map(|family| (family.into(), part.about.into())),
            app_id: part.package.map(|family| format!("{family}!App").into()),
            account,
            elevated: part.side == Side::Windows,
            core: part.priority > 8 && part.folder == SYSTEM32 || part.file == "fontdrvhost.exe",
            critical: part.critical || !program,
            protected: part.protected,
            services: SERVICES
                .iter()
                .filter(|service| service.runs && service.host == Host::Program(part.file))
                .map(|service| service.name)
                .collect(),
        });
        for _ in 0..part.times {
            let newborn = Newborn {
                unit,
                parent: self.pid_of(part.parent, session).unwrap_or_default(),
                session,
                class: part.class,
                priority: part.priority,
                weight: 1,
                works: true,
                mib: part.mib,
                threads: part.threads,
                handles: part.handles,
                born,
            };
            self.start(newborn, card.clone());
        }
    }

    /// The apps that are open when the story begins, and those that will start by themselves.
    pub(super) fn start_apps(&mut self) {
        let begins = self.first_filetime();
        let gib = self.pc.memory / GIB;
        let long_ago = begins - self.signed_in;
        // Only a person who has been there for a while has opened windows.
        let settled = long_ago >= 600 * TICKS_PER_S;
        let mut place = 0;
        for app in APPS {
            let about = |step: &super::Step| match step.deed.0 {
                Act::Does(who, doing) if is_it(app, who.0) => Some(doing),
                _ => None,
            };
            let meant: Vec<Doing> = self.steps.iter().filter_map(about).collect();
            if meant.iter().any(|doing| matches!(doing, Doing::Runs)) {
                // The scenario says when.
                continue;
            }
            let by_itself = app.windows.is_empty();
            let usual = app.from_gib <= gib && (by_itself || settled || app.name == TASKLUMEN);
            if !usual && meant.is_empty() {
                continue;
            }
            place += 1;
            let ago = if app.name == TASKLUMEN {
                // It has just been opened.
                TICKS_PER_S.min(long_ago)
            } else if by_itself || !settled {
                long_ago.saturating_sub((5 + 2 * place) * TICKS_PER_S)
            } else {
                let noise = self.noise.named(app.name);
                (long_ago as f64 * noise.between(90, 0.2, 0.9)) as u64
            };
            let late = !settled && (5 + 2 * place) * TICKS_PER_S >= long_ago;
            if late && meant.is_empty() {
                let second = (5 + 2 * place) - long_ago / TICKS_PER_S;
                self.arrivals.push((second, app));
            } else {
                self.start_app(app, begins - ago, None);
            }
        }
        for part in SYSTEM.iter().filter(|part| !part.runs) {
            let meant = |step: &super::Step| {
                matches!(step.deed.0, Act::Does(who, doing)
                    if who.0 == part.file && !matches!(doing, Doing::Runs))
            };
            let starts = |step: &super::Step| matches!(step.deed.0, Act::Does(who, Doing::Runs) if who.0 == part.file);
            if self.steps.iter().any(meant) && !self.steps.iter().any(starts) {
                self.start_part(part, 0, begins - (30 * TICKS_PER_S).min(long_ago));
            }
        }
    }

    /// `second` is when it happens, if that is in the story.
    fn start_app(&mut self, app: &'static App, born: u64, second: Option<u64>) {
        let unit = self.unit(app.name, Some(app), app.habit, SESSION, app.sleeps);
        self.units[unit].started = second;
        let most = app.parts.iter().map(|part| part.weight).max().unwrap_or(1);
        let gib = self.pc.memory / GIB;
        let modern = self.pc.build >= 22000;
        let mut first = None;
        let mut born = born;
        for part in app.parts {
            let times = match part.times {
                many @ 4.. => (u64::from(many) * gib.min(16) / 16).max(2) as u16,
                few => few,
            };
            let card = Arc::new(card_of(app, part));
            for _ in 0..times {
                let parent = match (part.service, first) {
                    (Some(_), _) => self.pid_of("services.exe", 0),
                    (None, Some(first)) => Some(first),
                    (None, None) => self
                        .pid_of(app.started_by, SESSION)
                        .or_else(|| self.pid_of("explorer.exe", SESSION)),
                };
                let in_session = part.service.is_none();
                let newborn = Newborn {
                    unit,
                    parent: parent.unwrap_or_default(),
                    session: if in_session { SESSION } else { 0 },
                    class: ProcClass::Program,
                    // Browsers let what nobody sees wait for everybody else.
                    priority: if modern && part.args.contains("--extension-process") {
                        4
                    } else {
                        8
                    },
                    weight: part.weight,
                    works: part.weight == most,
                    mib: part.mib,
                    threads: part.threads,
                    handles: part.handles,
                    born,
                };
                let pid = self.start(newborn, card.clone());
                first = first.or(in_session.then_some(pid));
                // The parts follow each other within a few milliseconds.
                born += 40_000;
            }
        }
    }

    fn unit(
        &mut self,
        name: &'static str,
        app: Option<&'static App>,
        habit: Habit,
        session: u32,
        sleeps: bool,
    ) -> usize {
        self.units.push(Unit {
            name: name.into(),
            app,
            habit,
            noise: self.noise.named(name).of(session.into()),
            started: None,
            sleeps,
            session,
            gone: false,
        });
        self.units.len() - 1
    }

    fn start(&mut self, new: Newborn, card: impl Into<Arc<Card>>) -> u32 {
        self.started += 1;
        let dice = self.noise.named("pids").number(self.started);
        // Windows gives out multiples of 4.
        let pid = if new.class == ProcClass::System {
            4
        } else {
            self.last_pid += 4 * (1 + (dice % 24) as u32);
            self.last_pid
        };
        let noise = self.noise.named("process").of(self.started);
        let usual = (usual_memory(&self.pc, new.mib) as f64 * noise.between(0, 0.86, 1.14)) as u64;
        self.processes.push(Process {
            id: ProcId {
                pid,
                start: if pid == 4 { 0 } else { new.born },
            },
            parent: new.parent,
            session: new.session,
            class: new.class,
            unit: new.unit,
            card: card.into(),
            weight: f64::from(new.weight),
            works: new.works,
            noise,
            usual_priority: new.priority,
            low: false,
            eco: false,
            suspended: false,
            usual,
            private: usual,
            shared: 0,
            peak: 0,
            commit: 0,
            usual_threads: new.threads.into(),
            usual_handles: new.handles.into(),
            threads: new.threads.into(),
            handles: new.handles.into(),
            user: Counter::default(),
            kernel: Counter::default(),
            cycles: Counter::default(),
            thread: Counter::default(),
            faults: Counter::default(),
            hard_faults: Counter::default(),
            reads: Counter::default(),
            writes: Counter::default(),
            others: Counter::default(),
            read: Counter::default(),
            written: Counter::default(),
            disk_read: Counter::default(),
            disk_written: Counter::default(),
            received: Counter::default(),
            sent: Counter::default(),
            engines: Vec::new(),
        });
        pid
    }

    /// The process of a file or a service, in this session if there are several.
    fn pid_of(&self, name: &str, session: u32) -> Option<u32> {
        let found = || {
            self.processes
                .iter()
                .filter(|process| process.is_called(name))
        };
        found()
            .find(|process| process.session == session)
            .or_else(|| found().next())
            .map(|process| process.id.pid)
    }

    /// Who starts and who ends in this second.
    pub(super) fn come_and_go(&mut self) {
        let second = self.second;
        let now = self.clock(second * 1000).saturating_sub(TICKS_PER_S / 20);
        let due: Vec<&'static App> = self
            .arrivals
            .extract_if(.., |(when, _)| *when <= second)
            .map(|(_, app)| app)
            .collect();
        for app in due {
            self.start_app(app, now, Some(second));
        }
        for step in self.steps.clone() {
            match step.deed.0 {
                Act::Does(who, Doing::Runs) if step.seconds.end == second => {
                    if let Some(unit) = self.unit_of(who) {
                        self.end(unit);
                    }
                }
                Act::Does(who, Doing::Runs) if step.seconds.start == second => {
                    if let Some(app) = APPS.iter().find(|app| is_it(app, who.0)) {
                        self.start_app(app, now, Some(second));
                    } else if let Some(part) = SYSTEM.iter().find(|part| part.file == who.0) {
                        self.start_part(part, 0, now);
                    }
                }
                Act::AnotherPerson if step.seconds.start == second => {
                    self.sign_in(OTHER_SESSION, now);
                }
                _ => {}
            }
        }
        // Now and then Windows does something small for an app, and it is gone before one looks.
        let dice = self.noise.named("visitor").of(second / 60);
        let comes = dice.number(0) % 30;
        if dice.at(1) < 0.5
            && let Some(part) = SYSTEM.iter().find(|part| part.file == VISITOR)
        {
            if second % 60 == comes {
                self.start_part(part, SESSION, now);
            } else if second % 60 == comes + 8 + dice.number(2) % 20
                && let Some(unit) = self.unit_of(super::Actor(VISITOR))
            {
                self.end(unit);
            }
        }
        // A build starts many small programs that nobody ever sees in a list.
        if self.unit_of(super::Actor("Ironwren Build")).is_some() {
            self.started += 2;
        }
    }

    pub(super) fn end(&mut self, unit: usize) {
        self.processes.retain(|process| process.unit != unit);
        self.units[unit].gone = true;
    }
}

/// Starts and ends now and then.
const VISITOR: &str = "backgroundTaskHost.exe";

/// What the host of a usual service does.
const HOST_HABIT: Habit = Habit {
    load: 1,
    burst: 14,
    disk: 1,
    net: 0,
    graphics: 0,
};

impl Process {
    /// How much of its time it spends inside Windows.
    pub(super) fn kernel_share(&self) -> f64 {
        match self.class {
            ProcClass::Program => self.noise.between(1, 0.12, 0.45),
            _ => 1.0,
        }
    }
}

/// Whether a scenario means this app.
fn is_it(app: &App, name: &str) -> bool {
    let is_part =
        |part: &Part| part.file == name || part.service.is_some_and(|service| service.name == name);
    app.name == name || app.parts.iter().any(is_part)
}

fn card_of(app: &App, part: &Part) -> Card {
    let folder = match app.home {
        Home::Programs(folder) => format!(r"C:\Program Files\{folder}"),
        Home::User(folder) => format!(r"{PROFILE}\AppData\Local\{folder}"),
        Home::Package(family) => {
            let (name, publisher) = family.split_once('_').unwrap_or((family, ""));
            format!(r"C:\Program Files\WindowsApps\{name}_3.2.11.0_x64__{publisher}")
        }
    };
    let path = format!(r"{folder}\{}", part.file);
    let quoted = format!("\"{path}\"");
    let words =
        iter::once(quoted.as_str()).chain([part.args].into_iter().filter(|a| !a.is_empty()));
    let family = match app.home {
        Home::Package(family) => Some(family),
        _ => None,
    };
    let service = part.service;
    Card {
        file: part.file.into(),
        command_line: words.collect::<Vec<_>>().join(" ").into(),
        path: Some(path.into()),
        about: if part.about.is_empty() {
            app.name
        } else {
            part.about
        }
        .into(),
        publisher: app.publisher.into(),
        package: family.map(|family| (family.into(), app.name.into())),
        app_id: family.map(|family| format!("{family}!App").into()),
        account: if service.is_some() {
            Account::System
        } else {
            Account::Person
        },
        elevated: part.elevated || service.is_some(),
        core: false,
        critical: false,
        protected: false,
        services: service.iter().map(|service| service.name).collect(),
    }
}
