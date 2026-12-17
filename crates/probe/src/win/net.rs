//! Network interfaces, routes and TCP.

use super::{MibTable, OrWhy, text};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    slice,
};
use tasklumen_core::model::{Why, raw::RawSegments};
use windows::{
    Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NETWORK_UNREACHABLE, WIN32_ERROR},
        NetworkManagement::{
            IpHelper::{
                GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                GetAdaptersAddresses, GetBestInterfaceEx, GetIfEntry2, GetIfStackTable,
                GetIfTable2, GetIpForwardTable2, GetNetworkConnectivityHint, GetTcpStatisticsEx2,
                IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IFSTACK_ROW, MIB_IPFORWARD_ROW2,
                MIB_TCPSTATS2,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::{
            NetworkListManager::{INetworkListManager, NetworkListManager},
            WinSock::{
                AF_INET, AF_INET6, AF_UNSPEC, NL_NETWORK_CONNECTIVITY_HINT,
                NetworkConnectivityCostHintFixed, NetworkConnectivityCostHintUnrestricted,
                NetworkConnectivityCostHintVariable, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
                SOCKADDR_INET,
            },
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::PWSTR,
};

/// A network interface, as Windows lists it. Many of them are no hardware.
#[derive(Clone, Debug)]
pub(crate) struct Interface {
    /// It stays the same over a restart.
    pub(crate) luid: u64,
    /// It can change.
    pub(crate) index: u32,
    /// The number of its kind in the standards of the internet.
    pub(crate) kind: u32,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) hardware: bool,
    /// Windows puts some programs between the hardware and the network, such as a firewall. Each of
    /// them looks like an interface that counts the same bytes again.
    pub(crate) filter: bool,
    pub(crate) connected: bool,
    /// Bytes.
    pub(crate) received: u64,
    pub(crate) sent: u64,
    /// Bits per second, to this PC and from it.
    pub(crate) speed: (u64, u64),
}

impl From<&MIB_IF_ROW2> for Interface {
    fn from(row: &MIB_IF_ROW2) -> Self {
        let flags = row.InterfaceAndOperStatusFlags._bitfield;
        Self {
            // SAFETY: every content of it is a number.
            luid: unsafe { row.InterfaceLuid.Value },
            index: row.InterfaceIndex,
            kind: row.Type,
            name: text(&row.Alias),
            description: text(&row.Description),
            hardware: flags & 1 != 0,
            filter: flags & 2 != 0,
            connected: row.OperStatus == IfOperStatusUp,
            received: row.InOctets,
            sent: row.OutOctets,
            speed: (row.ReceiveLinkSpeed, row.TransmitLinkSpeed),
        }
    }
}

/// All of them, also those that are not connected.
pub(crate) fn interfaces() -> Result<Vec<Interface>, Why> {
    let mut table = std::ptr::null_mut();
    // SAFETY: Windows writes the address of a table that then belongs to us.
    let table = unsafe {
        GetIfTable2(&mut table).or_why()?;
        MibTable::own(table).ok_or(Why::SourceFailed)?
    };
    // SAFETY: the table has this many rows. They are only read while it is there.
    let rows = unsafe {
        let table = table.raw();
        let first = (&raw const (*table).Table).cast::<MIB_IF_ROW2>();
        slice::from_raw_parts(first, (*table).NumEntries as usize)
    };
    Ok(rows.iter().map(Interface::from).collect())
}

/// One of them. It costs much less than all.
pub(crate) fn interface(luid: u64) -> Result<Interface, Why> {
    let mut row = MIB_IF_ROW2::default();
    row.InterfaceLuid.Value = luid;
    // SAFETY: Windows finds the interface by its number and fills in the rest.
    unsafe { GetIfEntry2(&mut row) }.or_why()?;
    Ok(Interface::from(&row))
}

/// Which interface lies directly below which: the index of the higher one, then of the lower one.
pub(crate) fn layers() -> Result<Vec<(u32, u32)>, Why> {
    let mut table = std::ptr::null_mut();
    // SAFETY: Windows writes the address of a table that then belongs to us.
    let table = unsafe {
        GetIfStackTable(&mut table).or_why()?;
        MibTable::own(table).ok_or(Why::SourceFailed)?
    };
    // SAFETY: the table has this many rows. They are only read while it is there.
    let rows = unsafe {
        let table = table.raw();
        slice::from_raw_parts(
            (&raw const (*table).Table).cast(),
            (*table).NumEntries as usize,
        )
    };
    let row = |row: &MIB_IFSTACK_ROW| (row.HigherLayerInterfaceIndex, row.LowerLayerInterfaceIndex);
    Ok(rows.iter().map(row).collect())
}

/// The interfaces that lead everywhere, and how far that way is. The smallest number wins, after
/// the number of the interface itself is added.
pub(crate) fn default_routes() -> Result<Vec<(u64, u32)>, Why> {
    let mut table = std::ptr::null_mut();
    // SAFETY: Windows writes the address of a table that then belongs to us.
    let table = unsafe {
        GetIpForwardTable2(AF_UNSPEC, &mut table).or_why()?;
        MibTable::own(table).ok_or(Why::SourceFailed)?
    };
    // SAFETY: the table has this many rows. They are only read while it is there.
    let rows = unsafe {
        let table = table.raw();
        slice::from_raw_parts(
            (&raw const (*table).Table).cast(),
            (*table).NumEntries as usize,
        )
    };
    let is_default = |row: &&MIB_IPFORWARD_ROW2| row.DestinationPrefix.PrefixLength == 0;
    // SAFETY: every content of the number of the interface is a number.
    let route = |row: &MIB_IPFORWARD_ROW2| unsafe { (row.InterfaceLuid.Value, row.Metric) };
    Ok(rows.iter().filter(is_default).map(route).collect())
}

/// The index of the interface that leads to the internet. `None`: there is no way. Windows only
/// looks into its own table, and nothing is sent.
pub(crate) fn way_out() -> Result<Option<u32>, Why> {
    // Two servers that everybody knows. Any public address would do.
    let v4 = SOCKADDR_INET::from(SocketAddr::from((Ipv4Addr::new(1, 1, 1, 1), 0)));
    let v6 = Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111);
    let v6 = SOCKADDR_INET::from(SocketAddr::from((v6, 0)));
    for address in [v4, v6] {
        let mut index = 0;
        // SAFETY: Windows reads an address of the kind that it says it is, and writes one number.
        let found = unsafe { GetBestInterfaceEx((&raw const address).cast(), &mut index) };
        match WIN32_ERROR(found) {
            ERROR_NETWORK_UNREACHABLE => {}
            found => {
                // Without IPv6, the question for it can fail in other ways.
                if let Err(why) = found.or_why() {
                    log::debug!("no answer about the way to the internet: {why:?}");
                    continue;
                }
                return Ok(Some(index));
            }
        }
    }
    Ok(None)
}

/// What [`interfaces`] does not say.
#[derive(Clone, Debug)]
pub(crate) struct Addresses {
    pub(crate) luid: u64,
    pub(crate) addresses: Vec<IpAddr>,
    pub(crate) dns_suffix: Option<String>,
    /// Less is better.
    pub(crate) metric: u32,
}

pub(crate) fn addresses() -> Result<Vec<Addresses>, Why> {
    const WORD: usize = size_of::<u64>();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut room = vec![0_u64; 4096];
    for _ in 0..4 {
        let mut size = u32::try_from(room.len().saturating_mul(WORD)).unwrap_or(u32::MAX);
        let first = room.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: Windows writes no more than `size` bytes. The room begins at an address that 8
        // divides.
        let asked = unsafe {
            GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(first), &mut size)
        };
        match WIN32_ERROR(asked) {
            ERROR_BUFFER_OVERFLOW => {
                room = vec![0; (size as usize).div_ceil(WORD).saturating_add(512)];
            }
            // SAFETY: the answer is complete, and the room stays as it is until the end.
            asked => return asked.or_why().map(|()| unsafe { chain(first) }),
        }
    }
    Err(Why::SourceFailed)
}

/// # Safety
///
/// `first` is the beginning of a complete answer of `GetAdaptersAddresses`.
unsafe fn chain(first: *const IP_ADAPTER_ADDRESSES_LH) -> Vec<Addresses> {
    let mut all = Vec::new();
    // SAFETY: each entry leads to the next one, and the last one to nothing.
    let mut next = unsafe { first.as_ref() };
    while let Some(entry) = next {
        let mut addresses = Vec::new();
        // SAFETY: as above.
        let mut address = unsafe { entry.FirstUnicastAddress.as_ref() };
        while let Some(one) = address {
            // SAFETY: the address is in the answer too.
            addresses.extend(unsafe { ip(one.Address.lpSockaddr) });
            // SAFETY: as above.
            address = unsafe { one.Next.as_ref() };
        }
        all.push(Addresses {
            // SAFETY: every content of it is a number.
            luid: unsafe { entry.Luid.Value },
            addresses,
            // SAFETY: the text is in the answer too.
            dns_suffix: unsafe { words(entry.DnsSuffix) },
            metric: entry.Ipv4Metric.min(entry.Ipv6Metric),
        });
        // SAFETY: as above.
        next = unsafe { entry.Next.as_ref() };
    }
    all
}

/// # Safety
///
/// It points to nothing or to text that ends with a zero.
unsafe fn words(words: PWSTR) -> Option<String> {
    if words.is_null() {
        return None;
    }
    // SAFETY: see above.
    let words = text(unsafe { words.as_wide() });
    (!words.is_empty()).then_some(words)
}

/// # Safety
///
/// It points to nothing or to an address of the kind that it says it is.
unsafe fn ip(address: *const SOCKADDR) -> Option<IpAddr> {
    // SAFETY: see above.
    let family = unsafe { address.as_ref() }?.sa_family;
    if family == AF_INET {
        // SAFETY: it is this kind. Every content of it is a number.
        let number = unsafe { (*address.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr };
        Some(Ipv4Addr::from(number.to_ne_bytes()).into())
    } else if family == AF_INET6 {
        // SAFETY: as above.
        let bytes = unsafe { (*address.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte };
        Some(Ipv6Addr::from(bytes).into())
    } else {
        None
    }
}

/// The packets of TCP that were sent, over IPv4 or IPv6.
pub(crate) fn tcp_segments(v6: bool) -> Result<RawSegments, Why> {
    let mut statistics = MIB_TCPSTATS2::default();
    let family = if v6 { AF_INET6 } else { AF_INET };
    // SAFETY: Windows fills in one structure.
    WIN32_ERROR(unsafe { GetTcpStatisticsEx2(&mut statistics, family.0.into()) }).or_why()?;
    Ok(RawSegments {
        sent: statistics.dw64OutSegs,
        resent: statistics.dwRetransSegs,
    })
}

/// Whether the connection has a limit, or costs more the more it is used.
pub(crate) fn is_metered() -> Result<bool, Why> {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    // SAFETY: Windows fills in one structure.
    unsafe { GetNetworkConnectivityHint(&mut hint) }.or_why()?;
    match hint.ConnectivityCost {
        cost if cost == NetworkConnectivityCostHintUnrestricted => Ok(false),
        cost if cost == NetworkConnectivityCostHintFixed
            || cost == NetworkConnectivityCostHintVariable =>
        {
            Ok(true)
        }
        // Windows does not know it, for example while there is no connection.
        _ => Err(Why::NotSupported),
    }
}

/// Whether Windows has reached the internet. The thread needs an [`super::Apartment`].
pub(crate) fn is_online() -> Result<bool, Why> {
    // SAFETY: COM is ready on this thread, and the object goes away before this returns.
    unsafe {
        let list: INetworkListManager =
            CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).or_why()?;
        list.IsConnectedToInternet()
            .or_why()
            .map(|yes| yes.as_bool())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::Apartment;

    /// A PC of a test can have no network at all, so only what must be true is checked.
    #[test]
    fn every_question_gets_an_answer() {
        let all = interfaces().unwrap();
        assert!(!all.is_empty());
        for one in &all {
            let alone = interface(one.luid).unwrap();
            assert_eq!((alone.index, &alone.name), (one.index, &one.name));
            assert!(alone.received >= one.received);
        }
        assert!(layers().unwrap().iter().all(|(a, b)| a != b || *a == 0));
        let known = addresses().unwrap();
        assert!(known.iter().all(|a| all.iter().any(|i| i.luid == a.luid)));
        let local = IpAddr::from(Ipv4Addr::LOCALHOST);
        assert!(known.iter().any(|a| a.addresses.contains(&local)));
        if let Some(way) = way_out().unwrap() {
            assert!(all.iter().any(|one| one.index == way && one.connected));
            assert!(!default_routes().unwrap().is_empty());
        }
        tcp_segments(false).unwrap();
        tcp_segments(true).unwrap();
        let _com = Apartment::enter().unwrap();
        is_online().unwrap();
    }
}
