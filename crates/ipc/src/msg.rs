//! The language between Tasklumen and its service.
//!
//! The service sends codes, never sentences: those are made by the app, in the language of the
//! user. Names in a message are for the screen only and never say what is meant.
//!
//! A change of any type here changes the wire. It needs a new [`PROTO`].

use crate::bounded::{BStr, BVec, Text};
use crate::frame::{FrameError, Kind, Message, wire_len};
use crate::ids::{EntryId, GrantRequestId, Mono, PlanId, ProcId};
use bitflags::bitflags;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ops::RangeInclusive;

/// The version of this protocol.
pub const PROTO: u16 = 1;

/// How often a subscriber can ask for samples, in milliseconds. Anything else is moved into this
/// range.
pub const INTERVAL_MS: RangeInclusive<u16> = 500..=10_000;

/// The processes that one plan or one answer can hold.
pub const MAX_TARGETS: usize = 256;

bitflags! {
    /// What a subscriber wants to know about each process.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Streams: u8 {
        const NET = 1;
        const DISK = 2;
    }
}

impl Serialize for Streams {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_u8(self.bits())
    }
}

/// The decoder of `bitflags` keeps bits that it does not know. Here they are an error.
impl<'de> Deserialize<'de> for Streams {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let bits = u8::deserialize(from)?;
        Self::from_bits(bits).ok_or_else(|| serde::de::Error::custom("unknown stream"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub proto: u16,
    pub role: Role,
    pub app_version: BStr<32>,
}

/// What a client says about itself. Because nobody can check it, a role only ever takes rights
/// away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Ui,
    Cli,
    /// A program of artificial intelligence sits behind it. It never gets a grant.
    Mcp,
    /// The program behind the question of Windows for administrator rights.
    Approver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// The first message of every connection.
    Hello(Hello),
    Subscribe {
        streams: Streams,
        interval_ms: u16,
    },
    Unsubscribe,
    GrantStatus,
    /// Answered with [`Reply::GrantPending`].
    RequestGrant,
    DropGrant,
    /// Answered with [`Reply::GrantTarget`].
    InspectGrant {
        request: GrantRequestId,
    },
    Approve {
        request: GrantRequestId,
    },
    /// Path, command line and user of a process.
    Details {
        proc: ProcId,
    },
    /// The files and folders that a process has open. `after` is the last handle of the page
    /// before, or 0.
    Handles {
        proc: ProcId,
        after: u32,
    },
    /// Answered with [`Reply::Plan`]. Nothing happens yet.
    Prepare {
        action: Action,
    },
    /// Does what the plan says.
    Commit {
        plan: PlanId,
    },
    Cancel {
        plan: PlanId,
    },
}

/// What a client needs for a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// The client itself runs with administrator rights.
    ElevatedToken,
    /// An administrator has approved this connection. Also for processes of the caller: the
    /// elevated ones have the same user, and their command lines must not reach a normal program.
    LiveGrant,
}

impl Request {
    pub const fn needs(&self) -> Needs {
        match self {
            Self::Hello(_)
            | Self::Subscribe { .. }
            | Self::Unsubscribe
            | Self::GrantStatus
            | Self::RequestGrant
            | Self::DropGrant => Needs::Nothing,
            Self::InspectGrant { .. } | Self::Approve { .. } => Needs::ElevatedToken,
            Self::Details { .. }
            | Self::Handles { .. }
            | Self::Prepare { .. }
            | Self::Commit { .. }
            | Self::Cancel { .. } => Needs::LiveGrant,
        }
    }
}

/// Everything that the service can do for a client. The list is closed: whoever controls a client
/// with a grant can do all of this, so a new entry needs a security review and a new [`PROTO`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    EndProcess {
        proc: ProcId,
    },
    /// The service finds the children itself.
    EndTree {
        root: ProcId,
    },
    Suspend {
        proc: ProcId,
    },
    Resume {
        proc: ProcId,
    },
    SetPriority {
        proc: ProcId,
        class: Priority,
    },
    SetAffinity {
        proc: ProcId,
        group: u16,
        mask: u64,
    },
    SetEfficiency {
        proc: ProcId,
        on: bool,
    },
    Service {
        id: EntryId,
        op: ServiceOp,
    },
    Session {
        id: u32,
        op: SessionOp,
    },
    /// Only entries that apply to every user of the PC.
    StartupToggle {
        source: StartupSource,
        id: EntryId,
        enabled: bool,
    },
}

/// Without "real time", which can make a PC unusable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Priority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ServiceOp {
    Start,
    Stop,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionOp {
    Disconnect,
    SignOff,
}

/// Where Windows finds the programs that start for every user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StartupSource {
    /// The key `Run` of the 64-bit registry.
    Run64,
    /// The key `Run` of the 32-bit registry.
    Run32,
    /// The startup folder for all users.
    CommonFolder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Hello {
        proto: u16,
        service_version: BStr<32>,
        grant: GrantState,
    },
    Ok,
    /// Waits for `tasklumen-elevate.exe`.
    GrantPending {
        request: GrantRequestId,
        expires_s: u16,
    },
    /// Who asked for the grant, so that the approver can look at that program.
    GrantTarget {
        client: ProcId,
        session: u32,
    },
    Grant(GrantState),
    Plan(Plan),
    Done {
        results: BVec<TargetResult, MAX_TARGETS>,
    },
    Details(ProcDetails),
    /// One page. `next` is the value for the following request, or `None` on the last page.
    /// [`HandlePage`] makes it.
    Handles {
        items: BVec<HandleInfo, MAX_HANDLES>,
        next: Option<u32>,
    },
    Err(Error),
}

/// What the service sends without being asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Sample(Box<ExtraSample>),
    GrantChanged(GrantState),
    /// The client reads too slowly, and this many samples are missing. The counters in the next one
    /// include them.
    Dropped {
        samples: u32,
    },
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GrantState {
    None,
    Pending,
    Active,
    /// The session is locked or disconnected.
    PausedLocked,
}

/// What [`Request::Commit`] will do: exactly the targets that are not refused, and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub id: PlanId,
    pub targets: BVec<Target, MAX_TARGETS>,
    pub expires_s: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub what: TargetId,
    pub name: Text<768>,
    pub check: TargetCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetId {
    Proc(ProcId),
    Service(EntryId),
    Session(u32),
    Startup(StartupSource, EntryId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TargetCheck {
    Ok,
    Warn(Warning),
    Refused(Refusal),
}

/// Worth a word before the user confirms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Warning {
    HostsServices,
    SystemAccount,
    OtherUser,
    HasDependents,
}

/// Why the service does not touch something, even for an administrator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    /// Windows stops with a blue screen when this process ends.
    Critical,
    Protected,
    CoreWindows,
    SecuritySoftware,
    /// The service itself or its client.
    SelfTarget,
    HostsServices,
    TooMany,
    Gone,
    /// Another process has this number now.
    IdentityChanged,
    NotAllowedByAcl,
    /// A check could not be made. Then the answer is no.
    CheckFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetResult {
    pub what: TargetId,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    AlreadyGone,
    Refused(Refusal),
    /// An error code of Windows.
    Win32(u32),
    TimedOut,
}

/// The answer to a whole request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Error {
    VersionMismatch {
        need: u16,
    },
    NeedGrant,
    /// The program is not the installed Tasklumen.
    ClientNotEligible,
    NotElevated,
    NoSuchRequest,
    Expired,
    /// A limit has been reached. Later it may work.
    Busy,
    /// This version of Windows or this role does not have it.
    Unsupported,
    Refused(Refusal),
}

/// The counters of all processes. Those whose counters moved come first if there are too many.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraSample {
    pub at: Mono,
    pub streams: Streams,
    pub procs: BVec<ExtraProc, 8192>,
    pub lost_events: u32,
}

/// Bytes since the subscription began. A missing number is `None`, never 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraProc {
    pub id: ProcId,
    pub net_rx: Option<u64>,
    pub net_tx: Option<u64>,
    pub disk_read: Option<u64>,
    pub disk_write: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcDetails {
    pub id: ProcId,
    pub path: Option<Text<98304>>,
    pub command_line: Option<Text<98304>>,
    pub user: Option<Text<768>>,
    pub elevated: Option<bool>,
}

/// An open file or folder. Other kinds of handles are not reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandleInfo {
    pub name: Text<3072>,
    pub access: u32,
}

impl Message for Request {
    const KIND: Kind = Kind::Request;
}

impl Message for Reply {
    const KIND: Kind = Kind::Reply;
}

impl Message for Event {
    const KIND: Kind = Kind::Event;
}

/// The most entries on one page of handles.
pub const MAX_HANDLES: usize = 4096;

/// The size at which a page of handles ends. The rest of the frame is a reserve.
const HANDLE_PAGE: usize = 900 * 1024;

/// Collects one page of [`Reply::Handles`]. 4,096 long names do not fit into a frame, so a page
/// also ends by its size.
#[derive(Debug, Default)]
pub struct HandlePage {
    items: BVec<HandleInfo, MAX_HANDLES>,
    size: usize,
}

impl HandlePage {
    /// `false`: the page is full, and this entry is not on it.
    pub fn push(&mut self, item: HandleInfo) -> Result<bool, FrameError> {
        let size = self.size.saturating_add(wire_len(&item)?);
        if size > HANDLE_PAGE || self.items.push(item).is_err() {
            return Ok(false);
        }
        self.size = size;
        Ok(true)
    }

    /// `next` is the last handle that was looked at, if there are more.
    pub fn finish(self, next: Option<u32>) -> Reply {
        Reply::Handles {
            items: self.items,
            next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{HEADER, MAX_S2C, encode};

    const PROC: ProcId = ProcId {
        pid: u32::MAX,
        start: u64::MAX,
    };

    /// The longest text of this type.
    fn text<const N: usize>() -> Text<N> {
        Text {
            s: BStr::new(&"x".repeat(N)).unwrap(),
            truncated: true,
        }
    }

    fn list<T: Clone, const N: usize>(element: T) -> BVec<T, N> {
        BVec::first_of(std::iter::repeat(element))
    }

    fn size<M: Message>(seq: u32, message: &M) -> usize {
        let size = encode(seq, message).unwrap().len() - HEADER;
        assert_eq!(size, wire_len(message).unwrap());
        assert!(size <= MAX_S2C as usize);
        size
    }

    #[test]
    fn the_longest_messages_fit_into_a_frame() {
        let bytes = Some(u64::MAX);
        let sample = Event::Sample(Box::new(ExtraSample {
            at: Mono(u64::MAX),
            streams: Streams::all(),
            procs: list(ExtraProc {
                id: PROC,
                net_rx: bytes,
                net_tx: bytes,
                disk_read: bytes,
                disk_write: bytes,
            }),
            lost_events: u32::MAX,
        }));
        assert_eq!(size(0, &sample), 8192 * 59 + 19);

        let what = TargetId::Startup(StartupSource::CommonFolder, EntryId([0xff; 16]));
        let plan = Reply::Plan(Plan {
            id: PlanId(u64::MAX),
            targets: list(Target {
                what,
                name: text(),
                check: TargetCheck::Refused(Refusal::CheckFailed),
            }),
            expires_s: u16::MAX,
        });
        assert_eq!(size(1, &plan), 256 * 791 + 16);

        let details = Reply::Details(ProcDetails {
            id: PROC,
            path: Some(text()),
            command_line: Some(text()),
            user: Some(text()),
            elevated: Some(true),
        });
        assert!((197_000..198_000).contains(&size(1, &details)));

        let outcome = Outcome::Win32(u32::MAX);
        let results = list(TargetResult { what, outcome });
        assert!(size(1, &Reply::Done { results }) < 8 * 1024);
    }

    #[test]
    fn a_page_of_handles_ends_before_the_frame_does() {
        let longest = HandleInfo {
            name: text(),
            access: u32::MAX,
        };
        let shortest = HandleInfo {
            name: Text::default(),
            access: 0,
        };
        for (item, expected) in [(longest, 299), (shortest, MAX_HANDLES)] {
            let mut page = HandlePage::default();
            let mut count = 0;
            while page.push(item.clone()).unwrap() {
                count += 1;
            }
            assert_eq!(count, expected);
            let reply = page.finish(Some(u32::MAX));
            assert!(size(1, &reply) <= HANDLE_PAGE + 16);
            let Reply::Handles { items, .. } = reply else {
                panic!("not a page");
            };
            assert_eq!(items.len(), count);
        }
    }

    #[test]
    fn an_unknown_stream_is_an_error() {
        assert_eq!(postcard::from_bytes(&[3]), Ok(Streams::all()));
        assert_eq!(postcard::from_bytes(&[0]), Ok(Streams::empty()));
        for bits in 4..=u8::MAX {
            assert!(postcard::from_bytes::<Streams>(&[bits]).is_err());
        }
    }
}
