use super::*;
use crate::bounded::BVec;
use crate::ids::Mono;
use crate::msg::{Error, ExtraSample, Streams};
use crate::win::random;
use crate::win::registry::{Lasting, Value};
use crate::win::sd::instance_pipe;
use crate::win::server::Listener;
use crate::win::testing::FakeRegistry;
use crate::win::token::Token;
use std::thread::JoinHandle;

const SOON: Duration = Duration::from_secs(10);

fn user() -> Sid {
    Token::of_this_process().unwrap().facts().unwrap().user
}

/// Whose a pipe is that this process creates: an administrator's objects belong to the group.
fn creator() -> Sid {
    let facts = Token::of_this_process().unwrap().facts().unwrap();
    if facts.elevated {
        Sid::ADMINISTRATORS
    } else {
        facts.user
    }
}

/// A service in a thread of this process. It answers with `script`: for each request the events
/// and the reply. It gives back what it has received, up to the end of the connection.
struct Service {
    name: String,
    thread: JoinHandle<Vec<Request>>,
}

type Script = Vec<(Vec<msg::Event>, Option<Reply>)>;

impl Service {
    fn new(script: Script) -> Self {
        let name = names::pipe::service(random::nonce().unwrap());
        let mut listener = Listener::new(&name, &instance_pipe(&user())).unwrap();
        let waiting = listener.listen().unwrap();
        let thread = thread::spawn(move || {
            assert_eq!(wait_any(&[waiting.as_handle()], Some(SOON)), Ok(Some(0)));
            serve(&waiting.accept().unwrap(), script)
        });
        Self { name, thread }
    }

    fn connect(&self) -> Result<Client, ClientError> {
        Client::connect_to(&self.name, &creator(), std::process::id(), Role::Ui)
    }
}

fn serve(pipe: &Pipe, script: Script) -> Vec<Request> {
    let mut channel = Channel::new(pipe, Side::Server).unwrap();
    let send = |channel: &mut Channel, frame: Vec<u8>| {
        if channel.send(frame).is_ok() {
            while channel.is_sending() == Ok(true) {
                wait_any(&[channel.sent()], Some(SOON)).unwrap();
            }
        }
    };
    let mut received = Vec::new();
    let mut script = script.into_iter();
    loop {
        let frame = match channel.receive() {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                assert!(
                    wait_any(&[channel.readable()], Some(SOON))
                        .unwrap()
                        .is_some()
                );
                continue;
            }
            Err(_) => return received,
        };
        received.push(frame.read().unwrap());
        let Some((events, reply)) = script.next() else {
            return received;
        };
        for event in events {
            send(&mut channel, encode(0, &event).unwrap());
        }
        if let Some(reply) = reply {
            send(&mut channel, encode(frame.seq, &reply).unwrap());
        }
    }
}

fn welcome(proto: u16) -> (Vec<msg::Event>, Option<Reply>) {
    let reply = Reply::Hello {
        proto,
        service_version: BStr::new("1.2.3").unwrap(),
        grant: GrantState::None,
    };
    (vec![], Some(reply))
}

fn sample(at: u64) -> msg::Event {
    msg::Event::Sample(Box::new(ExtraSample {
        at: Mono(at),
        streams: Streams::NET,
        procs: BVec::new(),
        lost_events: 0,
    }))
}

#[test]
fn the_first_words_are_a_hello() {
    let service = Service::new(vec![welcome(PROTO)]);
    let client = service.connect().unwrap();
    assert_eq!(client.service_version(), "1.2.3");
    assert_eq!(client.grant(), GrantState::None);
    drop(client);
    let hello = Request::Hello(Hello {
        proto: PROTO,
        role: Role::Ui,
        app_version: own_version().unwrap(),
    });
    assert_eq!(service.thread.join().unwrap(), [hello]);
}

#[test]
fn another_version_of_the_protocol_is_said_as_such() {
    let mismatch = ClientError::Service(Error::VersionMismatch { need: 2 });
    let answered = Service::new(vec![welcome(2)]);
    assert_eq!(answered.connect().unwrap_err(), mismatch);
    let refused = Reply::Err(Error::VersionMismatch { need: 2 });
    let refused = Service::new(vec![(vec![], Some(refused))]);
    assert_eq!(refused.connect().unwrap_err(), mismatch);
}

#[test]
fn a_user_with_too_many_connections_is_told_so() {
    let service = Service::new(vec![(vec![], Some(Reply::Err(Error::Busy)))]);
    assert_eq!(service.connect().unwrap_err(), ClientError::Busy);
}

#[test]
fn somebody_else_gets_nothing() {
    for (owner, process) in [
        (Sid::SYSTEM, std::process::id()),
        (creator(), std::process::id() ^ 1),
    ] {
        let service = Service::new(vec![]);
        let client = Client::connect_to(&service.name, &owner, process, Role::Ui);
        assert_eq!(client.unwrap_err(), ClientError::NotTheService);
        assert_eq!(service.thread.join().unwrap(), []);
    }
}

#[test]
fn only_a_name_of_ours_is_followed() {
    let machine = FakeRegistry::new();
    assert_eq!(published(&machine), Ok(None));
    machine
        .create_key(registry::SERVICE, Lasting::UntilRestart)
        .unwrap();
    let name = names::pipe::service(random::nonce().unwrap());
    for (written, expected) in [
        (name.clone(), Some(name)),
        (r"\\server\pipe\Tasklumen.v1.00".into(), None),
        (String::new(), None),
    ] {
        let value = Value::from_text(&written);
        machine
            .write(registry::SERVICE, registry::PIPE_NAME, &value)
            .unwrap();
        assert_eq!(published(&machine), Ok(expected));
    }
}

#[test]
fn events_during_a_request_are_not_lost() {
    let grant = GrantState::Active;
    let events = vec![
        sample(1),
        msg::Event::GrantChanged(GrantState::Active),
        sample(2),
    ];
    let service = Service::new(vec![welcome(PROTO), (events, Some(Reply::Grant(grant)))]);
    let mut client = service.connect().unwrap();
    let reply = client.request(&Request::GrantStatus, SOON);
    assert_eq!(reply, Ok(Reply::Grant(grant)));
    assert_eq!(client.grant(), grant);
    let changed = msg::Event::GrantChanged(grant);
    assert_eq!(client.next_event(Some(SOON), None), Ok(Some(changed)));
    // Only the newer one of the samples.
    assert_eq!(client.next_event(Some(SOON), None), Ok(Some(sample(2))));
    let nothing = client.next_event(Some(Duration::from_millis(1)), None);
    assert_eq!(nothing, Ok(None));
}

#[test]
fn samples_of_the_subscription_before_are_dropped() {
    let events = vec![sample(1), msg::Event::Dropped { samples: 3 }];
    let service = Service::new(vec![welcome(PROTO), (events, Some(Reply::Ok))]);
    let mut client = service.connect().unwrap();
    let subscribe = Request::Subscribe {
        streams: Streams::NET,
        interval_ms: 1000,
    };
    assert_eq!(client.request(&subscribe, SOON), Ok(Reply::Ok));
    let nothing = client.next_event(Some(Duration::from_millis(1)), None);
    assert_eq!(nothing, Ok(None));
}

#[test]
fn what_the_service_says_about_the_approval_is_remembered() {
    let pending = Reply::GrantPending {
        request: GrantRequestId([1; 16]),
        expires_s: 120,
    };
    let active = vec![msg::Event::GrantChanged(GrantState::Active)];
    let service = Service::new(vec![
        welcome(PROTO),
        (vec![], Some(pending)),
        (active, Some(Reply::Err(Error::Busy))),
        (vec![], Some(Reply::Ok)),
    ]);
    let mut client = service.connect().unwrap();
    client.request(&Request::RequestGrant, SOON).unwrap();
    assert_eq!(client.grant(), GrantState::Pending);
    // An error in an answer does not end the connection.
    let busy = client.request(&Request::GrantStatus, SOON);
    assert_eq!(busy, Err(ClientError::Service(Error::Busy)));
    assert_eq!(client.grant(), GrantState::Active);
    client.request(&Request::DropGrant, SOON).unwrap();
    assert_eq!(client.grant(), GrantState::None);
}

#[test]
fn after_a_missing_answer_the_connection_is_of_no_use() {
    let service = Service::new(vec![
        welcome(PROTO),
        (vec![], None),
        (vec![], Some(Reply::Ok)),
    ]);
    let mut client = service.connect().unwrap();
    let short = Duration::from_millis(20);
    let late = client.request(&Request::GrantStatus, short);
    assert_eq!(late, Err(ClientError::TimedOut));
    let next = client.request(&Request::GrantStatus, SOON);
    assert_eq!(next, Err(ClientError::TimedOut));
    assert_eq!(client.next_event(None, None), Err(ClientError::TimedOut));
}

#[test]
fn waiting_ends_with_a_signal_or_with_the_connection() {
    let service = Service::new(vec![welcome(PROTO)]);
    let mut client = service.connect().unwrap();
    let wake = event::Event::unnamed().unwrap();
    wake.set().unwrap();
    assert_eq!(client.next_event(None, Some(&wake)), Ok(None));
    // The script is over, so the service goes after this.
    let end = client.request(&Request::GrantStatus, SOON);
    assert_eq!(end, Err(ClientError::Closed));
    assert_eq!(client.next_event(None, None), Err(ClientError::Closed));
}

#[test]
fn a_pipe_without_a_free_end_is_busy_and_one_that_is_gone_is_not_there() {
    let name = names::pipe::service(random::nonce().unwrap());
    assert!(open_when_free(&name).unwrap().is_none());
    let mut listener = Listener::new(&name, &instance_pipe(&user())).unwrap();
    let waiting = listener.listen().unwrap();
    let _first = open_when_free(&name).unwrap().unwrap();
    let before = Instant::now();
    assert_eq!(open_when_free(&name).unwrap_err(), ClientError::Busy);
    assert!(before.elapsed() >= FREE_END - PAUSE);

    // A second end comes while somebody waits for it.
    let late = thread::spawn(move || open_when_free(&name).unwrap().is_some());
    thread::sleep(Duration::from_millis(50));
    let _second = listener.listen().unwrap();
    assert!(late.join().unwrap());
    drop(waiting);
}

#[test]
fn a_program_that_is_not_installed_has_no_approver() {
    let folder = tempfile::tempdir().unwrap();
    let error = approver(&Install::at(folder.path().into())).unwrap_err();
    assert!(error.is(ERROR_FILE_NOT_FOUND));
}
