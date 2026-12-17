//! A PC for tests. It answers like Windows, remembers what was done to it, and can let something
//! happen in the middle of an action.

use crate::audit::Record;
use crate::os::{
    Change, Failure, Listed, Name, Os, Presence, Service, SignedIn, StartupEntry, later,
};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tasklumen_ipc::ids::{EntryId, GrantRequestId, Mono, ProcId};
use tasklumen_ipc::msg::{HandlePage, ProcDetails, Refusal, Reply, SessionOp, StartupSource};
use tasklumen_ipc::win::sid::Sid;

/// Two accounts. Which ones does not matter, except that no service runs as one of them.
pub(crate) const USER: Sid = Sid::ANONYMOUS;
pub(crate) const ADMINISTRATOR: Sid = Sid::ADMINISTRATORS;

/// The program of a client.
#[derive(Debug)]
pub(crate) struct Program {
    pub(crate) id: ProcId,
    pub(crate) sign_in: u64,
    pub(crate) is_running: AtomicBool,
}

/// What must be given back to Windows. The PC counts them.
#[derive(Debug)]
pub(crate) struct Open<T> {
    value: T,
    _count: Arc<()>,
}

/// A process that can be a target.
#[derive(Clone, Debug)]
pub(crate) struct Running {
    pub(crate) id: ProcId,
    pub(crate) parent: u32,
    pub(crate) name: String,
    pub(crate) user: Sid,
    /// What the checks say about it.
    pub(crate) refusal: Option<Refusal>,
    /// It does not end, although Windows has told it to.
    pub(crate) is_stubborn: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Installed {
    pub(crate) name: String,
    pub(crate) process: Option<u32>,
    /// The services that must run as long as this one runs.
    pub(crate) needs: Vec<&'static str>,
    pub(crate) refusal: Option<Refusal>,
    /// It does not stop in time.
    pub(crate) is_stubborn: bool,
}

impl Installed {
    pub(crate) fn id(&self) -> EntryId {
        entry_id(&self.name)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Pc {
    pub(crate) now: u64,
    pub(crate) processes: Vec<Running>,
    pub(crate) services: Vec<Installed>,
    /// Programs that start for every user, and whether they are switched on.
    pub(crate) startup: Vec<(StartupSource, String, bool)>,
    /// Who uses each session. Those that are missing are not there.
    pub(crate) sessions: BTreeMap<u32, (Presence, SignedIn)>,
    /// Windows has lost the function that suspends a process.
    pub(crate) cannot_suspend: bool,
    /// This step does not work, and why.
    pub(crate) fails: Option<(&'static str, Failure)>,
    pub(crate) done: Vec<String>,
    pub(crate) log: Vec<Record>,
    requests: u8,
}

type Hook = Box<dyn FnMut(&'static str) + Send>;

#[derive(Default)]
pub(crate) struct Fake {
    pc: Mutex<Pc>,
    open: Arc<()>,
    /// Called at every step of a job, with its name.
    hook: Mutex<Option<Hook>>,
}

/// An identifier that depends on the name, so a test needs no list of them.
pub(crate) fn entry_id(name: &str) -> EntryId {
    let mut id = [0_u8; 16];
    for (index, byte) in name.bytes().enumerate() {
        let place = &mut id[index % 16];
        *place = place.wrapping_mul(31).wrapping_add(byte);
    }
    EntryId(id)
}

impl Fake {
    pub(crate) fn pc(&self) -> MutexGuard<'_, Pc> {
        self.pc.lock().unwrap()
    }

    pub(crate) fn wait(&self, time: Duration) {
        let mut pc = self.pc();
        pc.now = later(Mono(pc.now), time).0;
    }

    /// How many processes and rights are still held.
    pub(crate) fn open(&self) -> usize {
        Arc::strong_count(&self.open) - 1
    }

    pub(crate) fn at_every_step(&self, hook: impl FnMut(&'static str) + Send + 'static) {
        *self.hook.lock().unwrap() = Some(Box::new(hook));
    }

    /// What was done since the last call.
    pub(crate) fn done(&self) -> Vec<String> {
        std::mem::take(&mut self.pc().done)
    }

    /// The kinds of entries in the event log since the last call.
    pub(crate) fn logged(&self) -> Vec<String> {
        let log = std::mem::take(&mut self.pc().log);
        log.iter()
            .map(|entry| format!("{:?}", entry.event))
            .collect()
    }

    fn hold<T>(&self, value: T) -> Open<T> {
        Open {
            value,
            _count: self.open.clone(),
        }
    }

    fn step(&self, name: &'static str) -> Result<MutexGuard<'_, Pc>, Failure> {
        // The hook can end an approval, so it must not hold anything that this needs.
        let hook = self.hook.lock().unwrap().take();
        if let Some(mut hook) = hook {
            hook(name);
            self.hook.lock().unwrap().get_or_insert(hook);
        }
        let pc = self.pc();
        match pc.fails {
            Some((step, failure)) if step == name => Err(failure),
            _ => Ok(pc),
        }
    }
}

impl Pc {
    fn process(&self, id: ProcId) -> Result<&Running, Failure> {
        let gone = Failure::Refused(Refusal::Gone);
        let process = self.processes.iter().find(|one| one.id.pid == id.pid);
        let process = process.ok_or(gone)?;
        if process.id == id {
            Ok(process)
        } else {
            Err(Failure::Refused(Refusal::IdentityChanged))
        }
    }

    fn service(&mut self, name: &OsStr) -> Result<&mut Installed, Failure> {
        let service = self.services.iter_mut().find(|one| *one.name == *name);
        service.ok_or(Failure::Win32(1060))
    }

    /// Those that need the service come first, so that each can stop in this order.
    fn dependents(&self, name: &str) -> Vec<String> {
        let mut names = Vec::new();
        for service in &self.services {
            if service.process.is_some() && service.needs.contains(&name) {
                names.extend(self.dependents(&service.name));
                names.push(service.name.clone());
            }
        }
        names
    }
}

impl Os for Fake {
    type Process = Program;
    type Rights = Open<u64>;
    type Pinned = Open<ProcId>;

    fn now(&self) -> Mono {
        Mono(self.pc().now)
    }

    fn new_request(&self) -> Option<GrantRequestId> {
        let mut pc = self.pc();
        pc.requests += 1;
        Some(GrantRequestId([pc.requests; 16]))
    }

    fn is_running(&self, process: &Program) -> bool {
        process.is_running.load(Ordering::Relaxed)
    }

    fn presence(&self, session: u32) -> Presence {
        let answer = self.pc().sessions.get(&session).map(|one| one.0);
        // What happens here is newer than the answer.
        drop(self.step("presence"));
        answer.unwrap_or_default()
    }

    fn rights_of(&self, process: &Program, sign_in: u64) -> Option<Open<u64>> {
        drop(self.step("rights").ok()?);
        (process.sign_in == sign_in && self.is_running(process)).then(|| self.hold(sign_in))
    }

    fn log(&self, record: Record) {
        self.pc().log.push(record);
    }

    fn wake_sampler(&self) {}

    fn details(&self, _: &Open<u64>, process: ProcId) -> Result<ProcDetails, Failure> {
        self.step("details")?.process(process)?;
        Ok(ProcDetails {
            id: process,
            path: None,
            command_line: None,
            user: None,
            elevated: None,
        })
    }

    fn handles(&self, _: &Open<u64>, process: ProcId, after: u32) -> Result<Reply, Failure> {
        self.step("handles")?.process(process)?;
        Ok(HandlePage::default().finish(Some(after + 1)))
    }

    fn processes(&self, _: &Open<u64>) -> Result<Vec<Listed>, Failure> {
        let pc = self.step("processes")?;
        let list = pc.processes.iter().map(|process| Listed {
            id: process.id,
            parent: process.parent,
            name: Name::new(&process.name),
        });
        Ok(list.collect())
    }

    fn pin(
        &self,
        _: &Open<u64>,
        id: ProcId,
        change: Change,
        own: &[u32],
    ) -> Result<Open<ProcId>, Failure> {
        let pc = self.step("pin")?;
        if own.contains(&id.pid) {
            return Err(Failure::Refused(Refusal::SelfTarget));
        }
        if pc.cannot_suspend && matches!(change, Change::Suspend | Change::Resume) {
            return Err(Failure::Unsupported);
        }
        match pc.process(id)?.refusal {
            Some(refusal) => Err(Failure::Refused(refusal)),
            None => Ok(self.hold(id)),
        }
    }

    fn user_of(&self, _: &Open<u64>, process: &Open<ProcId>) -> Option<Sid> {
        let pc = self.step("user").ok()?;
        pc.process(process.value).ok().map(|process| process.user)
    }

    fn check_again(&self, _: &Open<u64>, process: &Open<ProcId>) -> Result<(), Failure> {
        let pc = self.step("check again")?;
        // This is the process that was opened, and not the one that has its number by now.
        let process = pc.processes.iter().find(|one| one.id == process.value);
        match process {
            None => Err(Failure::Refused(Refusal::Gone)),
            Some(process) => process
                .refusal
                .map_or(Ok(()), |refusal| Err(Failure::Refused(refusal))),
        }
    }

    fn change(&self, _: &Open<u64>, process: &Open<ProcId>, change: Change) -> Result<(), Failure> {
        let mut pc = self.step("change")?;
        let id = process.value;
        pc.done.push(format!("{change:?} {}", id.pid));
        if change == Change::End {
            pc.processes.retain(|one| one.id != id || one.is_stubborn);
        }
        Ok(())
    }

    fn wait_for_end(&self, processes: &[&Open<ProcId>], _: Duration) -> Vec<bool> {
        let pc = self.pc();
        let is_there = |id| pc.processes.iter().any(|one| one.id == id);
        processes.iter().map(|one| !is_there(one.value)).collect()
    }

    fn services(&self, _: &Open<u64>) -> Result<Vec<Service>, Failure> {
        let pc = self.step("services")?;
        let list = pc.services.iter().map(|service| Service {
            id: service.id(),
            name: service.name.clone().into(),
            shown_as: Name::new(&service.name),
            process: service.process,
        });
        Ok(list.collect())
    }

    fn check_service(&self, _: &Open<u64>, service: &Service) -> Result<(), Failure> {
        let mut pc = self.step("check service")?;
        let refusal = pc.service(&service.name)?.refusal;
        refusal.map_or(Ok(()), |refusal| Err(Failure::Refused(refusal)))
    }

    fn running_dependents(&self, _: &Open<u64>, service: &OsStr) -> Result<Vec<OsString>, Failure> {
        let pc = self.step("dependents")?;
        let names = pc.dependents(service.to_str().unwrap());
        Ok(names.into_iter().map(OsString::from).collect())
    }

    fn stop_service(&self, _: &Open<u64>, name: &OsStr) -> Result<(), Failure> {
        let mut pc = self.step("stop")?;
        if !pc.dependents(name.to_str().unwrap()).is_empty() {
            return Err(Failure::Win32(1051));
        }
        let service = pc.service(name)?;
        if service.process.is_none() {
            return Err(Failure::Refused(Refusal::Gone));
        }
        if service.is_stubborn {
            return Err(Failure::TimedOut);
        }
        service.process = None;
        pc.done.push(format!("stop {}", name.display()));
        Ok(())
    }

    fn start_service(&self, _: &Open<u64>, name: &OsStr) -> Result<(), Failure> {
        let mut pc = self.step("start")?;
        pc.service(name)?.process = Some(4000);
        pc.done.push(format!("start {}", name.display()));
        Ok(())
    }

    fn signed_in(&self, _: &Open<u64>, session: u32) -> Result<SignedIn, Failure> {
        let pc = self.step("signed in")?;
        let session = pc.sessions.get(&session);
        session
            .map(|(_, user)| user.clone())
            .ok_or(Failure::Refused(Refusal::Gone))
    }

    fn change_session(&self, _: &Open<u64>, session: u32, op: SessionOp) -> Result<(), Failure> {
        let mut pc = self.step("change session")?;
        pc.done.push(format!("{op:?} {session}"));
        Ok(())
    }

    fn startup_entries(
        &self,
        _: &Open<u64>,
        source: StartupSource,
    ) -> Result<Vec<StartupEntry>, Failure> {
        let pc = self.step("startup entries")?;
        let list = pc.startup.iter().filter(|entry| entry.0 == source);
        let list = list.map(|(_, name, _)| StartupEntry {
            id: entry_id(name),
            name: name.into(),
        });
        Ok(list.collect())
    }

    fn set_startup_entry(
        &self,
        _: &Open<u64>,
        source: StartupSource,
        name: &OsStr,
        enabled: bool,
    ) -> Result<(), Failure> {
        let mut pc = self.step("set startup entry")?;
        let entry = pc
            .startup
            .iter_mut()
            .find(|entry| entry.0 == source && *entry.1 == *name);
        entry.unwrap().2 = enabled;
        Ok(())
    }
}
