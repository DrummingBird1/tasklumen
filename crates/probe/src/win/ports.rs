//! Which ports are open.

use super::{OrWhy, text};
use crate::nt::{Block, bytes};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
    sync::Arc,
};
use tasklumen_core::model::{Proto, TcpState, Why, raw::RawPort};
use windows::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, WIN32_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, GetOwnerModuleFromPidAndInfo,
        TCP_TABLE_OWNER_MODULE_ALL, TCPIP_OWNER_MODULE_BASIC_INFO, TCPIP_OWNER_MODULE_INFO_BASIC,
        UDP_TABLE_OWNER_MODULE,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
};

/// How the rows of a table are laid out.
struct Layout {
    proto: Proto,
    v6: bool,
    size: usize,
    local: usize,
    /// Only TCP has them.
    remote: Option<(usize, usize)>,
    pid: usize,
    opened: usize,
    /// What Windows needs to find the service.
    owner: usize,
}

const TABLES: [Layout; 4] = [
    Layout {
        proto: Proto::Tcp,
        v6: false,
        size: 160,
        local: 4,
        remote: Some((12, 0)),
        pid: 20,
        opened: 24,
        owner: 32,
    },
    Layout {
        proto: Proto::Tcp,
        v6: true,
        size: 192,
        local: 0,
        remote: Some((24, 48)),
        pid: 52,
        opened: 56,
        owner: 64,
    },
    Layout {
        proto: Proto::Udp,
        v6: false,
        size: 160,
        local: 0,
        remote: None,
        pid: 8,
        opened: 16,
        owner: 32,
    },
    Layout {
        proto: Proto::Udp,
        v6: true,
        size: 176,
        local: 0,
        remote: None,
        pid: 24,
        opened: 32,
        owner: 48,
    },
];

/// Finds the service for a process and what a row says about the owner.
type Owners<'a> = &'a mut dyn FnMut(u32, [u64; 16]) -> Option<Arc<str>>;

/// All ports and connections of this PC.
pub(crate) fn ports() -> Result<Vec<RawPort>, Why> {
    // Many ports belong to the same service.
    let mut known = HashMap::new();
    let mut owner = |pid, info| {
        known
            .entry((pid, info))
            .or_insert_with(|| service_of(pid, &info))
            .clone()
    };
    let mut all = Vec::new();
    for layout in &TABLES {
        let table = table(layout)?;
        let ports = rows(Block::new(bytes(&table)), layout, &mut owner);
        all.extend(ports.ok_or(Why::SourceFailed)?);
    }
    Ok(all)
}

fn table(layout: &Layout) -> Result<Vec<u64>, Why> {
    /// New connections can come between two tries.
    const TRIES: usize = 5;
    const LIMIT: u32 = 64 << 20;
    let family = if layout.v6 { AF_INET6 } else { AF_INET };
    let mut room = vec![0_u64; 4096];
    for _ in 0..TRIES {
        let mut size = size_of_val(room.as_slice()) as u32;
        let place = Some(room.as_mut_ptr().cast());
        // SAFETY: Windows writes no more than `size` bytes, which are in the room, and one number.
        let asked = unsafe {
            match layout.proto {
                Proto::Tcp => GetExtendedTcpTable(
                    place,
                    &mut size,
                    false,
                    family.0.into(),
                    TCP_TABLE_OWNER_MODULE_ALL,
                    0,
                ),
                Proto::Udp => GetExtendedUdpTable(
                    place,
                    &mut size,
                    false,
                    family.0.into(),
                    UDP_TABLE_OWNER_MODULE,
                    0,
                ),
            }
        };
        if asked != ERROR_INSUFFICIENT_BUFFER.0 {
            WIN32_ERROR(asked).or_why()?;
            return Ok(room);
        }
        let more = size.saturating_add(size.div_euclid(4)).min(LIMIT);
        room = vec![0; (more as usize).div_ceil(8)];
    }
    Err(Why::SourceFailed)
}

fn rows(table: Block<'_>, layout: &Layout, owner: Owners<'_>) -> Option<Vec<RawPort>> {
    /// The rows begin where 8 divides the place.
    const FIRST: usize = 8;
    let count = table.u32(0)? as usize;
    table
        .entries(FIRST, count, layout.size)?
        .map(|row| port(row, layout, owner))
        .collect()
}

fn port(row: Block<'_>, layout: &Layout, owner: Owners<'_>) -> Option<RawPort> {
    let state = match layout.remote {
        Some((_, place)) => Some(state_of(row.u32(place)?)?),
        None => None,
    };
    let remote = match layout.remote {
        // Nobody is at the other end yet.
        Some((place, _)) if state != Some(TcpState::Listen) => Some(address(row, place, layout)?),
        _ => None,
    };
    let pid = row.u32(layout.pid)?;
    let mut info = [0; 16];
    for (number, place) in info.iter_mut().zip((layout.owner..).step_by(8)) {
        *number = row.u64(place)?;
    }
    Some(RawPort {
        proto: layout.proto,
        local: address(row, layout.local, layout)?,
        remote,
        state,
        pid,
        opened: Some(row.u64(layout.opened)?).filter(|time| *time != 0),
        // Only for services there is something to find.
        service: (info != [0; 16]).then(|| owner(pid, info)).flatten(),
    })
}

/// The address, for IPv6 the number of the network, and the port.
fn address(row: Block<'_>, place: usize, layout: &Layout) -> Option<SocketAddr> {
    let port = |place: usize| row.bytes(place).map(u16::from_be_bytes);
    Some(if layout.v6 {
        let address = Ipv6Addr::from(row.bytes::<16>(place)?);
        let network = row.u32(place.checked_add(16)?)?;
        let port = port(place.checked_add(20)?)?;
        SocketAddrV6::new(address, port, 0, network).into()
    } else {
        let address = Ipv4Addr::from(row.bytes::<4>(place)?);
        SocketAddrV4::new(address, port(place.checked_add(4)?)?).into()
    })
}

fn state_of(state: u32) -> Option<TcpState> {
    Some(match state {
        1 => TcpState::Closed,
        2 => TcpState::Listen,
        3 => TcpState::SynSent,
        4 => TcpState::SynReceived,
        5 => TcpState::Established,
        6 => TcpState::FinWait1,
        7 => TcpState::FinWait2,
        8 => TcpState::CloseWait,
        9 => TcpState::Closing,
        10 => TcpState::LastAck,
        11 => TcpState::TimeWait,
        12 => TcpState::DeleteTcb,
        _ => return None,
    })
}

/// `None`: Windows does not say it, which it often does not without special rights.
fn service_of(pid: u32, info: &[u64; 16]) -> Option<Arc<str>> {
    let mut room = [0_u64; 512];
    let mut size = size_of_val(&room) as u32;
    // SAFETY: Windows reads the 16 numbers, and writes no more than `size` bytes and one number.
    let asked = unsafe {
        GetOwnerModuleFromPidAndInfo(
            pid,
            info.as_ptr(),
            TCPIP_OWNER_MODULE_INFO_BASIC,
            room.as_mut_ptr().cast(),
            &mut size,
        )
    };
    WIN32_ERROR(asked).ok().ok()?;
    let all = Block::new(bytes(&room));
    // The structure begins with the address of the name, which is in the room too.
    const { assert!(std::mem::offset_of!(TCPIP_OWNER_MODULE_BASIC_INFO, pModuleName) == 0) };
    let place = all.offset_of(all.u64(0)?)?;
    let length = all.len().checked_sub(place)?.min(512);
    let units: Vec<u16> = (place..place.checked_add(length)?)
        .step_by(2)
        .map_while(|place| all.u16(place))
        .collect();
    let name = text(&units);
    (!name.is_empty()).then(|| name.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        mem::offset_of,
        net::{TcpListener, TcpStream, UdpSocket},
    };
    use windows::Win32::NetworkManagement::IpHelper::{
        MIB_TCP6ROW_OWNER_MODULE, MIB_TCP6TABLE_OWNER_MODULE, MIB_TCPROW_OWNER_MODULE,
        MIB_UDP6ROW_OWNER_MODULE, MIB_UDPROW_OWNER_MODULE,
    };

    #[test]
    fn the_places_are_those_of_windows() {
        let [tcp, tcp6, udp, udp6] = &TABLES;
        macro_rules! check {
            ($layout:ident, $row:ident, $local:ident, $pid:ident, $info:ident) => {
                assert_eq!($layout.size, size_of::<$row>());
                assert_eq!($layout.local, offset_of!($row, $local));
                assert_eq!($layout.pid, offset_of!($row, $pid));
                assert_eq!($layout.opened, offset_of!($row, liCreateTimestamp));
                assert_eq!($layout.owner, offset_of!($row, $info));
            };
        }
        check!(
            tcp,
            MIB_TCPROW_OWNER_MODULE,
            dwLocalAddr,
            dwOwningPid,
            OwningModuleInfo
        );
        check!(
            tcp6,
            MIB_TCP6ROW_OWNER_MODULE,
            ucLocalAddr,
            dwOwningPid,
            OwningModuleInfo
        );
        check!(
            udp,
            MIB_UDPROW_OWNER_MODULE,
            dwLocalAddr,
            dwOwningPid,
            OwningModuleInfo
        );
        check!(
            udp6,
            MIB_UDP6ROW_OWNER_MODULE,
            ucLocalAddr,
            dwOwningPid,
            OwningModuleInfo
        );
        let remote = offset_of!(MIB_TCP6ROW_OWNER_MODULE, ucRemoteAddr);
        assert_eq!(tcp6.remote.unwrap().0, remote);
        assert_eq!(offset_of!(MIB_TCP6TABLE_OWNER_MODULE, table), 8);
    }

    #[test]
    fn ports_of_this_test_are_found() {
        let own = std::process::id();
        let listeners = ["127.0.0.1:0", "[::1]:0"].map(|at| TcpListener::bind(at).unwrap());
        let sockets = ["127.0.0.1:0", "[::1]:0"].map(|at| UdpSocket::bind(at).unwrap());
        let stream = TcpStream::connect(listeners[0].local_addr().unwrap()).unwrap();
        let streams_address = stream.local_addr().unwrap();
        let all = ports().unwrap();
        let find = |proto, local: SocketAddr| {
            // The other end of the connection has the address of the listener too.
            let is_it = |port: &&RawPort| {
                port.proto == proto
                    && port.local == local
                    && port.remote.is_none_or(|remote| remote != streams_address)
            };
            all.iter().find(is_it).unwrap_or_else(|| panic!("{local}"))
        };
        for listener in &listeners {
            let port = find(Proto::Tcp, listener.local_addr().unwrap());
            assert_eq!((port.pid, port.state), (own, Some(TcpState::Listen)));
            assert_eq!(port.remote, None);
            assert!(port.opened.is_some());
        }
        for socket in &sockets {
            let port = find(Proto::Udp, socket.local_addr().unwrap());
            assert_eq!((port.pid, port.state), (own, None));
        }
        let port = find(Proto::Tcp, stream.local_addr().unwrap());
        assert_eq!(port.state, Some(TcpState::Established));
        assert_eq!(port.remote, Some(stream.peer_addr().unwrap()));
    }
}
