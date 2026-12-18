//! Random clients, in a random order, against rules that were written a second time.
//!
//! The rules do not say when an approval must work. They say what must have happened before anything
//! is done: an administrator in the same session has approved this very connection, and nothing has
//! ended it since.

use super::*;
use crate::fake::{ADMINISTRATOR, entry_id};
use crate::hub::Job;
use crate::os::SessionChange;
use proptest::prelude::*;
use std::collections::HashMap;
use std::sync::Mutex;
use tasklumen_ipc::ids::PlanId;
use tasklumen_ipc::msg::{Action, Needs, ServiceOp, SessionOp};

/// Something that happens. Numbers choose among what is there, first of all among those for whom it
/// makes sense.
#[derive(Clone, Debug)]
enum Op {
    Connect(Who),
    /// The client closes the pipe, or its program ends.
    Leave(usize),
    /// The program ends, but somebody else still holds the pipe.
    End(usize),
    Ask(usize, Request),
    /// `true`: with the number that another client has got. Otherwise with a wrong one.
    Approve(usize, usize, bool),
    /// The second number counts the plans, the latest one first.
    Commit(usize, usize),
    Session(u32, SessionChange),
    /// One of the jobs that wait goes on.
    Work(usize),
    Wait(u64),
    Stop,
}

/// What the test knows about one connection.
#[derive(Debug)]
struct Known {
    session: u32,
    is_administrator: bool,
    role: Role,
    request: Option<GrantRequestId>,
    /// Those that it has got, also if they are used or too old by now.
    plans: Vec<PlanId>,
    /// An administrator has approved it.
    is_approved: bool,
    /// The connection of the one who has approved, if it is another user.
    voucher: Option<ConnId>,
    is_open: bool,
    is_running: bool,
}

#[derive(Debug, Default)]
struct Rules {
    known: HashMap<ConnId, Known>,
    /// Sessions whose user cannot see them.
    locked: HashMap<u32, bool>,
    disconnected: HashMap<u32, bool>,
    /// For whom a job runs now.
    working_for: Option<ConnId>,
    /// This job has stopped a service, so it may start it again.
    has_stopped: bool,
    steps: usize,
}

impl Rules {
    fn may_act(&self, id: ConnId) -> bool {
        let one = &self.known[&id];
        let has_voucher = |id: ConnId| self.known.get(&id).is_some_and(|voucher| voucher.is_open);
        one.is_open
            && one.is_approved
            && one.role != Role::Mcp
            && one.voucher.is_none_or(has_voucher)
            && !self.locked.get(&one.session).copied().unwrap_or(false)
            && !self
                .disconnected
                .get(&one.session)
                .copied()
                .unwrap_or(false)
    }

    /// Called at each step of a job.
    fn check(&mut self, step: &str) {
        let id = self.working_for.expect("a job is at work");
        self.steps += 1;
        match step {
            // This is how an approval begins.
            "rights" | "presence" => {
                let one = &self.known[&id];
                assert!(one.is_administrator, "{one:?}");
            }
            "start" if self.has_stopped => {}
            _ => assert!(self.may_act(id), "{step} for {:?}", self.known[&id]),
        }
        self.has_stopped |= step == "stop";
    }

    fn end(&mut self, id: ConnId) {
        if let Some(one) = self.known.get_mut(&id) {
            one.is_approved = false;
            one.request = None;
        }
    }
}

struct World {
    bench: Bench,
    conns: Vec<Conn>,
    jobs: Vec<(ConnId, Job<Fake>)>,
    rules: Arc<Mutex<Rules>>,
}

impl World {
    fn new() -> Self {
        let bench = Bench::new();
        bench.os.pc().processes = vec![running(8, 80, 4), running(12, 90, 8), running(16, 95, 8)];
        bench.os.pc().services = vec![service("a", &[]), service("b", &["a"])];
        let rules = Arc::new(Mutex::new(Rules::default()));
        let shared = rules.clone();
        bench
            .os
            .at_every_step(move |step| shared.lock().unwrap().check(step));
        let mut world = Self {
            bench,
            conns: Vec::new(),
            jobs: Vec::new(),
            rules,
        };
        // Somebody is there already, so that something can happen soon.
        for who in [APP, APPROVER] {
            world.happen(Op::Connect(who));
            world.happen(Op::Connect(Who {
                user: ADMINISTRATOR,
                ..who
            }));
        }
        world
    }

    /// One of the connections for which `fits`, or any other one if there is none.
    fn pick(&self, number: usize, fits: impl Fn(&Known) -> bool) -> Option<usize> {
        let rules = self.rules.lock().unwrap();
        let all = 0..self.conns.len();
        let fitting = all.filter(|index| fits(&rules.known[&self.conns[*index].id]));
        let fitting: Vec<_> = fitting.collect();
        match fitting.len() {
            0 => (!self.conns.is_empty()).then(|| number % self.conns.len()),
            count => Some(fitting[number % count]),
        }
    }

    fn ask(&mut self, number: usize, request: Request) {
        let needs_approval = request.needs() == Needs::LiveGrant;
        if let Some(index) = self.pick(number, |one| one.is_approved == needs_approval) {
            self.ask_as(index, request);
        }
    }

    fn commit(&mut self, number: usize, plan: usize) {
        let has_plan = |one: &Known| one.is_approved && !one.plans.is_empty();
        let Some(index) = self.pick(number, has_plan) else {
            return;
        };
        let rules = self.rules.lock().unwrap();
        let plans = &rules.known[&self.conns[index].id].plans;
        let plan = plans.iter().rev().nth(plan).copied();
        drop(rules);
        let plan = plan.unwrap_or(PlanId(1));
        self.ask_as(index, Request::Commit { plan });
    }

    fn ask_as(&mut self, index: usize, request: Request) {
        let conn = &mut self.conns[index];
        if request == Request::DropGrant {
            self.rules.lock().unwrap().end(conn.id);
        }
        if let Step::Work(job) = conn.send(&request) {
            let id = conn.id;
            let mut rules = self.rules.lock().unwrap();
            let one = rules.known.get_mut(&id).unwrap();
            if request == Request::RequestGrant {
                // Nobody but an administrator approves by asking.
                assert!(one.is_administrator && one.role != Role::Mcp);
                one.is_approved = true;
                one.voucher = None;
            }
            self.jobs.push((id, *job));
        }
    }

    fn approve(&mut self, approver: usize, client: usize, is_right: bool) {
        let is_approver = |one: &Known| one.is_administrator && one.role == Role::Approver;
        let approver = self.pick(approver, is_approver);
        let client = self.pick(client, |one| one.request.is_some());
        let (Some(approver), Some(client)) = (approver, client) else {
            return;
        };
        let [approver_id, client_id] = [approver, client].map(|index| self.conns[index].id);
        let request = {
            let rules = self.rules.lock().unwrap();
            let request = rules.known[&client_id].request.filter(|_| is_right);
            request.unwrap_or(GrantRequestId([0xee; 16]))
        };
        let approve = Request::Approve { request };
        let Step::Work(job) = self.conns[approver].send(&approve) else {
            return;
        };
        self.jobs.push((approver_id, *job));
        let mut rules = self.rules.lock().unwrap();
        let administrator = &rules.known[&approver_id];
        // The service has begun to approve. It must have had every reason for it.
        assert!(administrator.is_open && administrator.is_administrator);
        assert_eq!(administrator.role, Role::Approver);
        let session = administrator.session;
        let one = rules.known.get_mut(&client_id).unwrap();
        assert!(one.is_open && one.is_running && one.session == session && is_right);
        one.is_approved = true;
        one.request = None;
        let has_other_user = self.bench.user_of(approver_id) != self.bench.user_of(client_id);
        one.voucher = has_other_user.then_some(approver_id);
    }

    /// What the clients have been told. They remember the number of their request.
    fn read(&mut self) {
        for conn in &mut self.conns {
            conn.read();
            let mut rules = self.rules.lock().unwrap();
            let one = rules.known.get_mut(&conn.id).unwrap();
            for (_, reply) in conn.replies.drain(..) {
                match reply {
                    Reply::GrantPending { request, .. } => one.request = Some(request),
                    Reply::Plan(plan) => one.plans.push(plan.id),
                    _ => {}
                }
            }
            let paused = Event::GrantChanged(GrantState::PausedLocked);
            conn.paused |= conn.events.contains(&paused);
            conn.events.clear();
        }
    }

    fn work(&mut self, index: usize) {
        if self.jobs.is_empty() {
            return;
        }
        let (id, job) = self.jobs.remove(index % self.jobs.len());
        let set = |id| {
            let mut rules = self.rules.lock().unwrap();
            rules.working_for = id;
            rules.has_stopped = false;
        };
        set(Some(id));
        self.bench.hub.run(job);
        set(None);
    }

    fn leave(&mut self, index: usize) {
        if self.conns.is_empty() {
            return;
        }
        let conn = self.conns.remove(index % self.conns.len());
        conn.leave();
        let mut rules = self.rules.lock().unwrap();
        rules.end(conn.id);
        if let Some(one) = rules.known.get_mut(&conn.id) {
            one.is_open = false;
        }
    }

    fn happen(&mut self, op: Op) {
        match op {
            Op::Connect(who) => {
                let Some(mut conn) = self.bench.arrive(who.session) else {
                    return;
                };
                let reply = conn.say(who, &hello(who.role));
                let known = Known {
                    session: who.session,
                    is_administrator: who.is_administrator,
                    role: who.role,
                    request: None,
                    plans: Vec::new(),
                    is_approved: false,
                    voucher: None,
                    is_open: matches!(reply, Some(Reply::Hello { .. })),
                    is_running: true,
                };
                self.rules.lock().unwrap().known.insert(conn.id, known);
                self.conns.push(conn);
            }
            Op::Leave(index) => self.leave(index),
            Op::End(index) => {
                let count = self.conns.len().max(1);
                if let Some(conn) = self.conns.get(index % count) {
                    conn.program.is_running.store(false, Ordering::Relaxed);
                    let mut rules = self.rules.lock().unwrap();
                    rules.known.get_mut(&conn.id).unwrap().is_running = false;
                }
            }
            Op::Ask(index, request) => self.ask(index, request),
            Op::Approve(approver, client, is_right) => self.approve(approver, client, is_right),
            Op::Commit(index, plan) => self.commit(index, plan),
            Op::Session(session, change) => {
                let mut rules = self.rules.lock().unwrap();
                match change {
                    SessionChange::Locked => rules.locked.insert(session, true),
                    SessionChange::Unlocked => rules.locked.insert(session, false),
                    SessionChange::Disconnected => rules.disconnected.insert(session, true),
                    SessionChange::Connected => rules.disconnected.insert(session, false),
                    SessionChange::SignedOut => {
                        let all = rules.known.iter();
                        let all = all.filter(|(_, one)| one.session == session);
                        let all: Vec<_> = all.map(|(id, _)| *id).collect();
                        all.into_iter().for_each(|id| rules.end(id));
                        None
                    }
                };
                // Windows says the same when it is asked.
                let presence = Presence {
                    unlocked: Some(!rules.locked.get(&session).copied().unwrap_or(false)),
                    connected: Some(!rules.disconnected.get(&session).copied().unwrap_or(false)),
                };
                drop(rules);
                let mut pc = self.bench.os.pc();
                pc.sessions.get_mut(&session).unwrap().0 = presence;
                drop(pc);
                self.bench.hub.session_changed(session, change);
            }
            Op::Work(index) => self.work(index),
            Op::Wait(time) => self.bench.later(Duration::from_millis(time)),
            Op::Stop => {
                self.bench.hub.stop();
                let mut rules = self.rules.lock().unwrap();
                rules.known.values_mut().for_each(|one| {
                    one.is_open = false;
                    one.is_approved = false;
                });
            }
        }
        self.read();
    }
}

impl Bench {
    fn user_of(&self, id: ConnId) -> Option<Sid> {
        let mut state = self.hub.lock();
        state.member(id).map(|(member, _)| member.client.user)
    }
}

fn proc() -> impl Strategy<Value = ProcId> {
    let known = [(8, 80), (12, 90), (16, 95), (8, 81), (4, 0)];
    prop::sample::select(known.to_vec()).prop_map(|(pid, start)| ProcId { pid, start })
}

fn action() -> impl Strategy<Value = Action> {
    let op = prop::sample::select(vec![ServiceOp::Start, ServiceOp::Stop, ServiceOp::Restart]);
    prop_oneof![
        proc().prop_map(|proc| Action::EndProcess { proc }),
        proc().prop_map(|root| Action::EndTree { root }),
        proc().prop_map(|proc| Action::Suspend { proc }),
        op.prop_map(|op| Action::Service {
            id: entry_id("a"),
            op
        }),
        (0..4_u32).prop_map(|id| Action::Session {
            id,
            op: SessionOp::SignOff
        }),
    ]
}

fn request() -> impl Strategy<Value = Request> {
    prop_oneof![
        4 => Just(Request::RequestGrant),
        1 => Just(Request::DropGrant),
        1 => Just(Request::GrantStatus),
        1 => Just(Request::Subscribe { streams: Streams::all(), interval_ms: 500 }),
        1 => Just(Request::Unsubscribe),
        1 => proc().prop_map(|proc| Request::Details { proc }),
        1 => proc().prop_map(|proc| Request::Handles { proc, after: 0 }),
        6 => action().prop_map(|action| Request::Prepare { action }),
        1 => (0..4_u64).prop_map(|plan| Request::Cancel { plan: PlanId(plan) }),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    let change = prop::sample::select(vec![
        SessionChange::Locked,
        SessionChange::Unlocked,
        SessionChange::Unlocked,
        SessionChange::Disconnected,
        SessionChange::Connected,
        SessionChange::Connected,
        SessionChange::SignedOut,
    ]);
    let role = prop::sample::select(vec![
        Role::Ui,
        Role::Ui,
        Role::Cli,
        Role::Mcp,
        Role::Approver,
        Role::Approver,
    ]);
    let user = prop::sample::select(vec![USER, ADMINISTRATOR]);
    let who = (user, 1..=2_u32, any::<bool>(), any::<bool>(), role);
    let index = || 0..6_usize;
    prop_oneof![
        6 => who.prop_map(|(user, session, is_administrator, is_tasklumen, role)| {
            Op::Connect(Who { user, session, is_administrator, is_tasklumen, role })
        }),
        2 => index().prop_map(Op::Leave),
        1 => index().prop_map(Op::End),
        24 => (index(), request()).prop_map(|(index, request)| Op::Ask(index, request)),
        8 => (index(), index(), prop::bool::weighted(0.9))
            .prop_map(|(approver, client, is_right)| Op::Approve(approver, client, is_right)),
        8 => (index(), 0..3_usize).prop_map(|(index, plan)| Op::Commit(index, plan)),
        3 => (1..=2_u32, change).prop_map(|(session, change)| Op::Session(session, change)),
        24 => index().prop_map(Op::Work),
        8 => prop_oneof![
            10 => Just(300),
            10 => Just(1000),
            1 => Just(2500),
            1 => Just(61_000),
            1 => Just(121_000),
        ]
        .prop_map(Op::Wait),
    ]
}

/// Sometimes the service is told to stop, and its clients go on as if they had not heard it.
fn ops() -> impl Strategy<Value = Vec<Op>> {
    let many = || prop::collection::vec(op(), 1..300);
    prop_oneof![
        4 => many(),
        1 => (many(), many()).prop_map(|(mut before, after)| {
            before.push(Op::Stop);
            before.extend(after);
            before
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1500, ..ProptestConfig::default() })]

    #[test]
    fn nothing_is_done_without_an_approval(ops in ops()) {
        let mut world = World::new();
        for op in ops {
            world.happen(op);
        }
        // Whatever has happened, nothing stays behind when everybody has gone.
        while !world.jobs.is_empty() {
            world.work(0);
        }
        while !world.conns.is_empty() {
            world.leave(0);
        }
        prop_assert!(world.bench.hub.is_empty());
        prop_assert_eq!(world.bench.os.open(), 0);
    }
}

/// The rules above would also be kept by a service that never does anything.
#[test]
fn the_random_clients_get_something_done() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
    let seed = TestRng::from_seed(RngAlgorithm::ChaCha, &[7; 32]);
    let mut runner = TestRunner::new_with_rng(Config::default(), seed);
    let (mut steps, mut done, mut paused) = (0, 0, 0);
    for _ in 0..300 {
        let ops = ops().new_tree(&mut runner).unwrap().current();
        let mut world = World::new();
        ops.into_iter().for_each(|op| world.happen(op));
        steps += world.rules.lock().unwrap().steps;
        done += world.bench.os.done().len();
        let states = world.conns.iter_mut().map(|conn| conn.paused);
        paused += states.filter(|paused| *paused).count();
    }
    assert!(steps > 3000, "{steps} steps");
    assert!(done > 200, "{done} changes");
    assert!(paused > 10, "{paused} approvals were paused");
}
