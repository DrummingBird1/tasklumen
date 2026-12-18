//! What has to be true before this program approves anything, without a call to Windows.

use std::ffi::OsString;
use std::fmt;
use tasklumen_ipc::ids::{GrantRequestId, ProcId};
use tasklumen_ipc::names::arg;
use tasklumen_ipc::win::client::ClientError;
use tasklumen_ipc::win::error::WinError;

/// What the command line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    SelfCheck,
    Approve(GrantRequestId),
}

impl Order {
    /// The first word that we know counts. `words` are those after the name of the program.
    pub(crate) fn read(words: impl IntoIterator<Item = OsString>) -> Result<Self, Refused> {
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            if word == arg::SELF_CHECK {
                return Ok(Self::SelfCheck);
            }
            if word == arg::APPROVE {
                let request = words.next();
                let request = request.as_deref().and_then(|request| request.to_str());
                let request = request.and_then(|request| request.parse().ok());
                return request.map(Self::Approve).ok_or(Refused::NoOrder);
            }
        }
        Err(Refused::NoOrder)
    }
}

/// Who wants the approval. The service says so.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    pub(crate) client: ProcId,
    pub(crate) session: u32,
}

/// Windows and the service.
pub(crate) trait World {
    /// The program of the client. While this exists, its number cannot go to another one.
    type Client;

    fn target(&mut self, request: GrantRequestId) -> Result<Target, Refused>;

    /// The Windows session in which this program runs, and in which the administrator was asked.
    fn session(&self) -> Result<u32, Refused>;

    fn open(&self, client: ProcId) -> Result<Self::Client, Refused>;

    /// Whether it is one of our programs, from the folder that only administrators can change.
    fn is_tasklumen(&self, client: &Self::Client) -> bool;

    fn approve(&mut self, request: GrantRequestId) -> Result<(), Refused>;

    /// Returns when the service ends the connection.
    fn stay(&mut self);
}

/// Approves the request, or finds out why not.
///
/// Whoever sits in front of this session has said yes to a question of Windows that names
/// Tasklumen. So nobody else may get the approval: no other session, and no other program.
pub(crate) fn approve(world: &mut impl World, request: GrantRequestId) -> Result<(), Refused> {
    let target = world.target(request)?;
    if target.session != world.session()? {
        return Err(Refused::OtherSession);
    }
    let client = world.open(target.client)?;
    if !world.is_tasklumen(&client) {
        return Err(Refused::NotTasklumen);
    }
    world.approve(request)?;
    drop(client);
    // If the administrator is not the user of the client, his sign-in exists only as long as this
    // program runs, and the service uses it. If he is, the service ends the connection at once.
    world.stay();
    Ok(())
}

/// Why nothing was approved. Only the exit code tells it to the world: a second message after the
/// question of Windows would not help anybody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    NoOrder,
    OtherSession,
    /// The client has ended.
    Gone,
    NotTasklumen,
    Service(ClientError),
    Windows(WinError),
}

impl From<ClientError> for Refused {
    fn from(error: ClientError) -> Self {
        Self::Service(error)
    }
}

impl From<WinError> for Refused {
    fn from(error: WinError) -> Self {
        Self::Windows(error)
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOrder => f.write_str("Tasklumen starts this program when it needs it"),
            Self::OtherSession => f.write_str("the request comes from another session"),
            Self::Gone => f.write_str("the program that asked has ended"),
            Self::NotTasklumen => f.write_str("the program that asked is not Tasklumen"),
            Self::Service(error) => error.fmt(f),
            Self::Windows(error) => error.fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tasklumen_ipc::msg::Error;

    const REQUEST: GrantRequestId = GrantRequestId([7; 16]);
    const CLIENT: ProcId = ProcId { pid: 8, start: 9 };
    const NO: Refused = Refused::Service(ClientError::Service(Error::NoSuchRequest));

    type Steps = Rc<RefCell<Vec<&'static str>>>;

    struct Fake {
        steps: Steps,
        target: Result<Target, Refused>,
        session: Result<u32, Refused>,
        client: Result<(), Refused>,
        is_tasklumen: bool,
        approval: Result<(), Refused>,
    }

    struct Opened(Steps);

    impl Drop for Opened {
        fn drop(&mut self) {
            self.0.borrow_mut().push("let go");
        }
    }

    impl World for Fake {
        type Client = Opened;

        fn target(&mut self, request: GrantRequestId) -> Result<Target, Refused> {
            assert_eq!(request, REQUEST);
            self.target
        }

        fn session(&self) -> Result<u32, Refused> {
            self.session
        }

        fn open(&self, client: ProcId) -> Result<Opened, Refused> {
            assert_eq!(client, CLIENT);
            self.client.map(|()| Opened(self.steps.clone()))
        }

        fn is_tasklumen(&self, _: &Opened) -> bool {
            self.is_tasklumen
        }

        fn approve(&mut self, request: GrantRequestId) -> Result<(), Refused> {
            assert_eq!(request, REQUEST);
            self.steps.borrow_mut().push("approve");
            self.approval
        }

        fn stay(&mut self) {
            self.steps.borrow_mut().push("stay");
        }
    }

    impl Fake {
        fn new() -> Self {
            let target = Target {
                client: CLIENT,
                session: 3,
            };
            Self {
                steps: Steps::default(),
                target: Ok(target),
                session: Ok(3),
                client: Ok(()),
                is_tasklumen: true,
                approval: Ok(()),
            }
        }
    }

    /// What becomes of it, and what was done.
    fn run(change: impl FnOnce(&mut Fake)) -> (Result<(), Refused>, Vec<&'static str>) {
        let mut world = Fake::new();
        change(&mut world);
        let result = approve(&mut world, REQUEST);
        (result, world.steps.take())
    }

    #[test]
    fn the_client_is_held_until_the_service_has_answered() {
        let (result, steps) = run(|_| ());
        assert_eq!(result, Ok(()));
        assert_eq!(steps, ["approve", "let go", "stay"]);
    }

    #[test]
    fn nothing_is_approved_after_any_doubt() {
        let (result, steps) = run(|world| world.target = Err(NO));
        assert_eq!((result, steps), (Err(NO), vec![]));
        let (result, steps) = run(|world| world.session = Ok(4));
        assert_eq!((result, steps), (Err(Refused::OtherSession), vec![]));
        let (result, steps) = run(|world| world.session = Err(NO));
        assert_eq!((result, steps), (Err(NO), vec![]));
        let (result, steps) = run(|world| world.client = Err(Refused::Gone));
        assert_eq!((result, steps), (Err(Refused::Gone), vec![]));
        let (result, steps) = run(|world| world.is_tasklumen = false);
        let expected = (Err(Refused::NotTasklumen), vec!["let go"]);
        assert_eq!((result, steps), expected);
    }

    #[test]
    fn a_refusal_of_the_service_is_the_end() {
        let (result, steps) = run(|world| world.approval = Err(NO));
        assert_eq!(result, Err(NO));
        assert_eq!(steps, ["approve", "let go"]);
    }

    #[test]
    fn the_command_line_names_one_request() {
        let read = |words: &[&str]| Order::read(words.iter().map(OsString::from));
        let request = REQUEST.to_string();
        let approve = Ok(Order::Approve(REQUEST));
        assert_eq!(read(&["--approve", &request]), approve);
        // A newer program may say more than this one knows.
        assert_eq!(read(&["--new", "--approve", &request, "--more"]), approve);
        assert_eq!(read(&["--selfcheck"]), Ok(Order::SelfCheck));
        let nothing: [&[&str]; 7] = [
            &[],
            &[&request],
            &["--approve"],
            &["--approve", "--approve", &request],
            &["--approve", &request[1..]],
            &["--approve", &format!("{request}0")],
            &["--approve=07070707070707070707070707070707"],
        ];
        for words in nothing {
            assert_eq!(read(words), Err(Refused::NoOrder), "{words:?}");
        }
    }
}
