//! The hub with a PC that is not there. A client of these tests sends what a real one would send,
//! and reads the same bytes.

mod actions;
mod approval;
mod fuzz;
mod limits;
mod services;

use super::{Client, ConnId, Hub, Step};
use crate::fake::{Fake, Installed, Program, Running, USER};
use crate::os::{Name, Presence, SignedIn};
use crate::outbox::{Mailbox, Next};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use tasklumen_ipc::bounded::BStr;
use tasklumen_ipc::frame::{FrameReader, Kind, Side};
use tasklumen_ipc::ids::{GrantRequestId, ProcId};
use tasklumen_ipc::msg::{
    Action, Error, Event, GrantState, Hello, Outcome, PROTO, Plan, Reply, Request, Role, Streams,
};
use tasklumen_ipc::win::sid::Sid;

/// A service with its PC. In session 1 and 2 somebody is there.
struct Bench {
    hub: Arc<Hub<Fake>>,
    os: Arc<Fake>,
}

/// Who connects, as Windows says it.
#[derive(Clone, Copy, Debug)]
struct Who {
    user: Sid,
    session: u32,
    is_administrator: bool,
    is_tasklumen: bool,
    role: Role,
}

const APP: Who = Who {
    user: USER,
    session: 1,
    is_administrator: false,
    is_tasklumen: true,
    role: Role::Ui,
};

/// What Windows starts after the user has said yes.
const APPROVER: Who = Who {
    is_administrator: true,
    is_tasklumen: false,
    role: Role::Approver,
    ..APP
};

/// One client.
struct Conn {
    hub: Arc<Hub<Fake>>,
    id: ConnId,
    program: Arc<Program>,
    mailbox: Arc<Mailbox>,
    reader: FrameReader,
    seq: u32,
    replies: Vec<(u32, Reply)>,
    events: Vec<Event>,
    /// Its approval was paused at least once. For the random clients.
    paused: bool,
}

pub(crate) fn hello(role: Role) -> Request {
    Request::Hello(Hello {
        proto: PROTO,
        role,
        app_version: BStr::new("1.2.3").unwrap(),
    })
}

/// A process of the user.
fn running(pid: u32, start: u64, parent: u32) -> Running {
    Running {
        id: ProcId { pid, start },
        parent,
        name: format!("{pid}.exe"),
        user: USER,
        refusal: None,
        is_stubborn: false,
    }
}

/// A service that runs, and the services that it needs.
fn service(name: &str, needs: &[&'static str]) -> Installed {
    Installed {
        name: name.to_owned(),
        process: Some(500),
        needs: needs.to_vec(),
        refusal: None,
        is_stubborn: false,
    }
}

impl Bench {
    fn new() -> Self {
        let os = Arc::new(Fake::default());
        for session in 1..=2 {
            let user = SignedIn {
                name: Name::new("somebody"),
                since: 7,
            };
            os.pc().sessions.insert(session, (Presence::HERE, user));
        }
        let version = BStr::new("1.2.3").unwrap();
        let hub = Arc::new(Hub::new(os.clone(), version, Streams::all()));
        Self { hub, os }
    }

    /// Opens the pipe and says nothing.
    fn arrive(&self, session: u32) -> Option<Conn> {
        let mailbox = Arc::new(Mailbox::new(|| {}));
        let id = self.hub.arrive(session, mailbox.clone())?;
        static PID: AtomicU32 = AtomicU32::new(1000);
        let pid = PID.fetch_add(4, Ordering::Relaxed);
        Some(Conn {
            hub: self.hub.clone(),
            id,
            program: Arc::new(Program {
                id: ProcId { pid, start: 1 },
                sign_in: 77,
                is_running: AtomicBool::new(true),
            }),
            mailbox,
            reader: FrameReader::new(Side::Client),
            seq: 0,
            replies: Vec::new(),
            events: Vec::new(),
            paused: false,
        })
    }

    /// Opens the pipe and says hello.
    fn try_connect(&self, who: Who) -> (Conn, Reply) {
        let mut conn = self.arrive(who.session).expect("nobody else came");
        let reply = conn.say(who, &hello(who.role)).expect("an answer");
        (conn, reply)
    }

    fn connect(&self, who: Who) -> Conn {
        let (conn, reply) = self.try_connect(who);
        assert!(matches!(reply, Reply::Hello { .. }), "{reply:?}");
        conn
    }

    /// The app has asked, and the user has said yes. Returns the connection of the program that
    /// has approved.
    fn approve_as(&self, app: &mut Conn, approver: Who) -> Conn {
        let request = app.request_grant();
        let mut approver = self.connect(approver);
        assert_eq!(approver.ask(Request::Approve { request }), Reply::Ok);
        let active = Event::GrantChanged(GrantState::Active);
        assert_eq!(app.events(), [active]);
        approver
    }

    fn approve(&self, app: &mut Conn) {
        self.approve_as(app, APPROVER).leave();
    }

    /// An app with an approval.
    fn connect_approved(&self) -> Conn {
        let mut app = self.connect(APP);
        self.approve(&mut app);
        app
    }

    fn wait(&self, time: Duration) {
        self.os.wait(time);
    }

    /// Time passes, and the service looks around.
    fn later(&self, time: Duration) {
        self.os.wait(time);
        self.hub.tick();
    }
}

impl Conn {
    /// The first message.
    fn say(&mut self, who: Who, request: &Request) -> Option<Reply> {
        let client = Client {
            process: self.program.clone(),
            id: self.program.id,
            user: who.user,
            session: who.session,
            sign_in: 77,
            is_administrator: who.is_administrator,
            is_tasklumen: who.is_tasklumen,
        };
        self.seq += 1;
        self.hub.welcome(self.id, client, self.seq, request);
        self.answer()
    }

    fn send(&mut self, request: &Request) -> Step<Fake> {
        self.seq += 1;
        self.hub.receive(self.id, self.seq, request)
    }

    /// Asks, lets the service do the work, and reads the answer.
    fn ask(&mut self, request: Request) -> Reply {
        if let Step::Work(job) = self.send(&request) {
            self.hub.run(*job);
        }
        self.answer().expect("an answer")
    }

    fn request_grant(&mut self) -> GrantRequestId {
        let reply = self.ask(Request::RequestGrant);
        let Reply::GrantPending { request, expires_s } = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(expires_s, 120);
        request
    }

    fn grant(&mut self) -> GrantState {
        let reply = self.ask(Request::GrantStatus);
        let Reply::Grant(state) = reply else {
            panic!("{reply:?}");
        };
        state
    }

    fn prepare(&mut self, action: Action) -> Plan {
        match self.ask(Request::Prepare { action }) {
            Reply::Plan(plan) => plan,
            reply => panic!("{reply:?}"),
        }
    }

    fn commit(&mut self, plan: &Plan) -> Result<Vec<Outcome>, Error> {
        match self.ask(Request::Commit { plan: plan.id }) {
            Reply::Done { results } => Ok(results.iter().map(|result| result.outcome).collect()),
            Reply::Err(error) => Err(error),
            reply => panic!("{reply:?}"),
        }
    }

    /// Reads everything that was sent. `true`: the service has closed the connection.
    fn read(&mut self) -> bool {
        loop {
            let frame = match self.mailbox.next() {
                Next::Send(frame) => frame,
                Next::Wait => return false,
                Next::Close => return true,
            };
            let mut rest = frame.as_slice();
            while !rest.is_empty() {
                let space = self.reader.space();
                let (piece, next) = rest.split_at(space.len().min(rest.len()));
                space[..piece.len()].copy_from_slice(piece);
                rest = next;
                let Some(frame) = self.reader.filled(piece.len()).unwrap() else {
                    continue;
                };
                if frame.kind == Kind::Event {
                    self.events.push(frame.read().unwrap());
                } else {
                    self.replies.push((frame.seq, frame.read().unwrap()));
                }
            }
        }
    }

    /// The answer to the last request. There is never another one.
    fn answer(&mut self) -> Option<Reply> {
        self.read();
        let (seq, reply) = self.replies.pop()?;
        assert_eq!(seq, self.seq);
        assert_eq!(self.replies, []);
        Some(reply)
    }

    /// What was told without a question.
    fn events(&mut self) -> Vec<Event> {
        self.read();
        std::mem::take(&mut self.events)
    }

    fn is_closed(&mut self) -> bool {
        self.read()
    }

    /// The client closes the pipe, or its program ends.
    fn leave(&self) {
        self.hub.left(self.id);
    }
}

fn refused(error: Error) -> Reply {
    Reply::Err(error)
}
