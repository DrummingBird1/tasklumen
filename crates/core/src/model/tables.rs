//! Sessions, services, ports and reports of Windows.

use super::{Mono, ProcId, Sig, SignalId};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc, time::Duration};

/// Somebody who is signed in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: u32,
    pub state: SessionState,
    /// The session of the user of this program.
    pub own: bool,
    pub user: Sig<Arc<str>>,
    /// The time of signing in, on the clock of [`ProcId::start`].
    pub signin: Sig<u64>,
    /// Since the last input.
    pub idle: Sig<Duration>,
    /// The PC from which a remote session comes.
    pub client: Sig<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionState {
    Active,
    Connected,
    Disconnected,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceRow {
    /// The name that Windows uses, such as `wuauserv`.
    pub name: Arc<str>,
    /// The name for people, in the language of Windows.
    pub display_name: Arc<str>,
    pub state: ServiceState,
    /// The process it runs in.
    pub proc: Option<ProcId>,
    /// It may share its process with other services.
    pub shared: bool,
    /// Windows starts one for each user and adds a changing number to the name.
    pub per_user: bool,
    pub start: Sig<ServiceStart>,
    /// The group of the service host that runs it, such as `netsvcs`.
    pub host_group: Sig<Arc<str>>,
    pub description: Sig<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceState {
    Stopped,
    StartPending,
    StopPending,
    Running,
    ContinuePending,
    PausePending,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceStart {
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
}

/// A port that is open on this PC, or a connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortRow {
    pub proto: Proto,
    pub local: SocketAddr,
    /// Only for a TCP connection.
    pub remote: Option<SocketAddr>,
    /// Only for TCP.
    pub state: Option<TcpState>,
    pub pid: u32,
    /// `None`: the process has ended, or its number belongs to another one by now.
    pub owner: Option<ProcId>,
    /// The services behind it, if the process is a service host.
    pub services: Vec<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Proto {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TcpState {
    Closed,
    Listen,
    SynSent,
    SynReceived,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    DeleteTcb,
}

/// Something that Windows wrote into its event log. The text of the event is never read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SysEvent {
    pub signal: SignalId,
    pub event_id: u16,
    pub at: Mono,
    /// For display only. It can jump when somebody sets the clock.
    pub unix_s: i64,
    /// Which update or which scan it is about. It joins the beginning with the end.
    pub link: Option<u128>,
}
