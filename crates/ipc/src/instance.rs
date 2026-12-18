//! What a second start, the launcher, setup and `tl` can ask a running Tasklumen.
//!
//! Every program of the user can ask the same. So there is no action, no path and no history here,
//! only what that user can see anyway.

use crate::bounded::{BStr, BVec, Word};
use crate::frame::{Kind, Message};
use crate::ids::{Nonce, ProcId};
use crate::names;
use crate::page::PageRef;
use crate::verdict::VerdictWire;
use crate::version::AppVersion;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppRequest {
    /// Open the window or bring it to the front. The thread of the window answers with
    /// [`AppReply::Shown`] before it does so: that is how a program that hangs is recognised.
    Show {
        page: Option<PageRef>,
        /// The event [`names::object::ready`] to set once the window is there.
        ready: Option<Nonce>,
    },
    /// The newest sentence with its evidence.
    Why,
    Status,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AppReply {
    Shown,
    Why(Box<VerdictWire>),
    Status(AppStatus),
}

impl Message for AppRequest {
    const KIND: Kind = Kind::Request;
}

impl Message for AppReply {
    const KIND: Kind = Kind::Reply;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppStatus {
    pub version: BStr<32>,
    pub processes: Input,
    pub cpu: Input,
    pub memory: Input,
    pub surface: Surface,
    pub stretched: BVec<Stretched, 64>,
    /// The collectors that do not work, by their stable names.
    pub failed: BVec<Word<24>, 64>,
}

/// Whether the app has a real value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    Value,
    Unavailable(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    /// There is no second sample yet.
    NotSampledYet,
    /// This PC has no such value.
    NotSupported,
    NeedsService,
    /// Windows refused.
    AccessDenied,
    SourceFailed,
    /// Stopped to save power.
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Surface {
    Visible,
    Minimized,
    Hidden,
}

/// A collector that runs this many times less often than planned, because it costs too much.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stretched {
    pub collector: Word<24>,
    pub times: u32,
}

impl AppStatus {
    /// Whether a new version works: it has real values for the processes, the processor and the
    /// memory. A value that `old`, the version before it, could not read either does not count.
    ///
    /// Setup and the update of a per-user copy ask this before they give up the old version.
    pub fn proves_itself(&self, old: Option<&Self>) -> bool {
        let before = old.map_or([Input::Value; 3], Self::inputs);
        let now = self.inputs().into_iter().zip(before);
        // "Not yet" says nothing about what the old version could do.
        now.into_iter().all(|(new, old)| match old {
            Input::Value | Input::Unavailable(Why::NotSampledYet) => new == Input::Value,
            Input::Unavailable(_) => true,
        })
    }

    fn inputs(&self) -> [Input; 3] {
        [self.processes, self.cpu, self.memory]
    }
}

/// What the shared memory [`names::object::INSTANCE`] holds: which process has the window, and
/// where its pipe is.
///
/// | offset | size | field |
/// |---|---|---|
/// | 0 | 4 | [`InstanceInfo::COMPLETE`] |
/// | 4 | 4 | number of the process |
/// | 8 | 8 | its start time |
/// | 16 | 16 | end of the name of its pipe |
/// | 32 | 4 | length of the version |
/// | 36 | 32 | version |
///
/// Numbers are little endian. Programs of two versions read this, so a new field may follow these,
/// but none of them may change. Everything in it comes from a program of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceInfo {
    pub version: AppVersion,
    pub process: ProcId,
    pub suffix: Nonce,
}

impl InstanceInfo {
    pub const SIZE: usize = 68;

    /// The first four bytes. The app writes them last and a reader looks at them first, so nobody
    /// takes half of an entry for a whole one.
    pub const COMPLETE: u32 = u32::from_le_bytes(*b"TLM1");

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        let version = self.version.as_str().as_bytes();
        let length = u32::try_from(version.len()).unwrap_or(0);
        let fields = [
            &Self::COMPLETE.to_le_bytes()[..],
            &self.process.pid.to_le_bytes(),
            &self.process.start.to_le_bytes(),
            &self.suffix.0,
            &length.to_le_bytes(),
            version,
        ];
        for (place, byte) in bytes.iter_mut().zip(fields.into_iter().flatten()) {
            *place = *byte;
        }
        bytes
    }

    /// `None` unless every field is right.
    pub fn from_bytes(bytes: &[u8; Self::SIZE]) -> Option<Self> {
        let mut rest = bytes.as_slice();
        if u32::from_le_bytes(take(&mut rest)?) != Self::COMPLETE {
            return None;
        }
        let pid = u32::from_le_bytes(take(&mut rest)?);
        let start = u64::from_le_bytes(take(&mut rest)?);
        let suffix = Nonce(take(&mut rest)?);
        let length = usize::try_from(u32::from_le_bytes(take(&mut rest)?)).ok()?;
        let version = std::str::from_utf8(rest.get(..length)?).ok()?;
        if pid == 0 {
            return None;
        }
        Some(Self {
            version: AppVersion::new(version).ok()?,
            process: ProcId { pid, start },
            suffix,
        })
    }

    pub fn pipe_name(&self) -> String {
        names::pipe::instance(self.suffix)
    }
}

fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    let (first, later) = rest.split_first_chunk()?;
    *rest = later;
    Some(*first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(processes: Input, cpu: Input) -> AppStatus {
        AppStatus {
            version: BStr::new("1.4.0").unwrap(),
            processes,
            cpu,
            memory: Input::Value,
            surface: Surface::Visible,
            stretched: BVec::new(),
            failed: BVec::new(),
        }
    }

    #[test]
    fn a_new_version_must_read_what_the_old_one_could() {
        use Input::{Unavailable, Value};
        let works = status(Value, Value);
        let no_cpu = status(Value, Unavailable(Why::SourceFailed));
        let not_yet = status(Value, Unavailable(Why::NotSampledYet));
        assert!(works.proves_itself(None));
        assert!(works.proves_itself(Some(&no_cpu)));
        for missing in [&no_cpu, &not_yet] {
            assert!(!missing.proves_itself(None));
            assert!(!missing.proves_itself(Some(&works)));
            // An old app that had just started is no excuse.
            assert!(!missing.proves_itself(Some(&not_yet)));
            assert!(missing.proves_itself(Some(&no_cpu)));
        }
        let no_processes = status(Unavailable(Why::SourceFailed), Value);
        assert!(!no_processes.proves_itself(Some(&no_cpu)));
    }

    fn info() -> InstanceInfo {
        InstanceInfo {
            version: AppVersion::new("1.5.0-beta.2").unwrap(),
            process: ProcId {
                pid: 4711,
                start: 133_800_000_000_000_000,
            },
            suffix: Nonce([0xab; 16]),
        }
    }

    #[test]
    fn the_entry_of_an_instance_comes_back() {
        let bytes = info().to_bytes();
        assert_eq!(InstanceInfo::from_bytes(&bytes), Some(info()));
        // The layout is read by other versions.
        assert_eq!(&bytes[..4], b"TLM1");
        assert_eq!(&bytes[4..8], &4711_u32.to_le_bytes());
        assert_eq!(&bytes[36..48], b"1.5.0-beta.2");
        let longest = InstanceInfo {
            version: AppVersion::new(&format!("1.0.0-{}", "a".repeat(26))).unwrap(),
            ..info()
        };
        assert_eq!(InstanceInfo::from_bytes(&longest.to_bytes()), Some(longest));
    }

    #[test]
    fn a_wrong_entry_is_no_instance() {
        let right = info().to_bytes();
        let wrong = |change: fn(&mut [u8; InstanceInfo::SIZE])| {
            let mut bytes = right;
            change(&mut bytes);
            InstanceInfo::from_bytes(&bytes)
        };
        assert_eq!(wrong(|b| b.fill(0)), None);
        assert_eq!(wrong(|b| b[..4].fill(0)), None);
        assert_eq!(wrong(|b| b[4..8].fill(0)), None);
        assert_eq!(wrong(|b| b[32..36].fill(0xff)), None);
        assert_eq!(wrong(|b| b[32] = 33), None);
        assert_eq!(wrong(|b| b[32] = 0), None);
        assert_eq!(wrong(|b| b[36] = b'\\'), None);
        assert_eq!(wrong(|b| b[36] = 0xff), None);
    }
}
