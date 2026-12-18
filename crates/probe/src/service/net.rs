//! The bytes that each process sends and receives, from `Microsoft-Windows-Kernel-Network`.
//!
//! The provider names the process by its number only. The numbers are added up here and given to
//! the process that has the number when they are read.

use crate::win::trace::{Event, Field, Provider, Session, Sink};
use std::{
    collections::HashMap,
    mem,
    sync::{Arc, Mutex, PoisonError},
};
use tasklumen_core::model::Why;
use windows::{Win32::System::Diagnostics::Etw::TRACE_LEVEL_INFORMATION, core::GUID};

/// The name in `contracts.md`. Whoever looks at the sessions of Windows sees whose it is.
const NAME: &str = "Tasklumen-Net";

/// Sent and received over TCP and UDP, each on IPv4 and IPv6. Read from the manifest with
/// `wevtutil gp Microsoft-Windows-Kernel-Network /ge /gm`: the keywords are 0x10 for IPv4 and 0x20
/// for IPv6.
const PROVIDER: Provider = Provider {
    guid: GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88),
    level: TRACE_LEVEL_INFORMATION as u8,
    keywords: 0x10 | 0x20,
    events: &[10, 11, 26, 27, 42, 43, 58, 59],
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Received,
    Sent,
}

fn way(id: u16) -> Option<Way> {
    match id {
        10 | 26 | 42 | 58 => Some(Way::Sent),
        11 | 27 | 43 | 59 => Some(Way::Received),
        _ => None,
    }
}

/// Where the fields lie in one kind of event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    pid: usize,
    size: usize,
    to: usize,
    from: usize,
    /// 4 or 16 bytes.
    address: usize,
}

impl Layout {
    /// `None` if a field is missing, has another size, or comes after one whose size varies.
    fn of(fields: &[Field]) -> Option<Self> {
        let mut found: [Option<(usize, usize)>; 4] = [None; 4];
        let mut at = 0_usize;
        for field in fields {
            if found.iter().all(Option::is_some) {
                break;
            }
            let slot = ["PID", "size", "daddr", "saddr"]
                .iter()
                .position(|name| field.name.eq_ignore_ascii_case(name));
            let size = field.size?;
            if let Some(place) = slot.and_then(|slot| found.get_mut(slot)) {
                *place = Some((at, size));
            }
            at = at.checked_add(size)?;
        }
        let [
            Some((pid, 4)),
            Some((size, 4)),
            Some((to, to_size)),
            Some((from, from_size)),
        ] = found
        else {
            return None;
        };
        (to_size == from_size && matches!(to_size, 4 | 16)).then_some(Self {
            pid,
            size,
            to,
            from,
            address: to_size,
        })
    }

    /// The process and the bytes. `None` for traffic that does not leave the PC.
    fn read(self, data: &[u8]) -> Option<(u32, u64)> {
        let number = |at: usize| {
            let bytes = data.get(at..at.checked_add(4)?)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let address = |at: usize| data.get(at..at.checked_add(self.address)?);
        let (to, from) = (address(self.to)?, address(self.from)?);
        if to == from || is_loopback(to) || is_loopback(from) {
            return None;
        }
        Some((number(self.pid)?, number(self.size)?.into()))
    }
}

/// No adapter carries it. Otherwise a local proxy or database would look like the biggest user of
/// the network.
fn is_loopback(address: &[u8]) -> bool {
    matches!(
        address,
        [127, ..]
            | [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
            | [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127, ..]
    )
}

/// What came in since the last time.
#[derive(Debug, Default)]
pub(crate) struct Taken {
    /// Received and sent, by the number of the process.
    pub(crate) bytes: HashMap<u32, [u64; 2]>,
    /// Sends and receives, counted or not.
    pub(crate) events: u64,
    /// Those that Windows lost, and those whose fields could not be found.
    pub(crate) lost: u32,
}

#[derive(Default)]
struct Table {
    layouts: HashMap<u16, Option<Layout>>,
    taken: Taken,
}

#[derive(Default)]
struct Counter(Mutex<Table>);

impl Sink for Counter {
    fn event(&self, event: &Event<'_>) {
        let Some(way) = way(event.id()) else {
            return;
        };
        let mut table = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let layout = *table
            .layouts
            .entry(event.id())
            .or_insert_with(|| Layout::of(&event.fields().ok()?));
        let taken = &mut table.taken;
        taken.events = taken.events.saturating_add(1);
        let Some(layout) = layout else {
            taken.lost = taken.lost.saturating_add(1);
            return;
        };
        let Some((pid, size)) = layout.read(event.data()) else {
            return;
        };
        let bytes = taken.bytes.entry(pid).or_default();
        let index = usize::from(way == Way::Sent);
        if let Some(sum) = bytes.get_mut(index) {
            *sum = sum.saturating_add(size);
        }
    }
}

/// Counts as long as it lives.
pub(crate) struct Net {
    counter: Arc<Counter>,
    /// Declared after the counter, so it ends first and nothing counts any more then.
    session: Session,
    /// What Windows had lost when it was asked the last time.
    lost_before: u32,
}

impl Net {
    pub(crate) fn start() -> Result<Self, Why> {
        let counter = Arc::new(Counter::default());
        let session = Session::start(NAME, &PROVIDER, counter.clone())?;
        Ok(Self {
            counter,
            session,
            lost_before: 0,
        })
    }

    pub(crate) fn take(&mut self) -> Taken {
        let lost = self.session.lost().unwrap_or(self.lost_before);
        let more_lost = lost.saturating_sub(self.lost_before);
        self.lost_before = lost;
        let mut table = self
            .counter
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut taken = mem::take(&mut table.taken);
        taken.lost = taken.lost.saturating_add(more_lost);
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, size: Option<usize>) -> Field {
        Field {
            name: name.into(),
            size,
        }
    }

    /// As the manifest of Windows 11 describes TCP over IPv4 and UDP over IPv6.
    fn fields(address: usize) -> Vec<Field> {
        vec![
            field("PID", Some(4)),
            field("size", Some(4)),
            field("daddr", Some(address)),
            field("saddr", Some(address)),
            field("dport", Some(2)),
            field("sport", Some(2)),
            field("connid", None),
        ]
    }

    #[test]
    fn the_fields_are_found_by_their_names() {
        let v4 = Layout::of(&fields(4)).unwrap();
        assert_eq!(
            (v4.pid, v4.size, v4.to, v4.from, v4.address),
            (0, 4, 8, 12, 4)
        );
        let v6 = Layout::of(&fields(16)).unwrap();
        assert_eq!((v6.to, v6.from, v6.address), (8, 24, 16));
        let mut varying = fields(4);
        varying.insert(0, field("text", None));
        assert_eq!(Layout::of(&varying), None);
        assert_eq!(Layout::of(&fields(6)), None);
        assert_eq!(Layout::of(&fields(4)[..3]), None);
    }

    #[test]
    fn traffic_inside_the_pc_is_not_counted() {
        let layout = Layout::of(&fields(4)).unwrap();
        let event = |to: [u8; 4], from: [u8; 4]| {
            let mut data = Vec::new();
            data.extend(1234_u32.to_le_bytes());
            data.extend(1500_u32.to_le_bytes());
            data.extend(to);
            data.extend(from);
            layout.read(&data)
        };
        assert_eq!(
            event([93, 184, 216, 34], [192, 168, 1, 5]),
            Some((1234, 1500))
        );
        assert_eq!(event([127, 0, 0, 1], [192, 168, 1, 5]), None);
        assert_eq!(event([192, 168, 1, 5], [192, 168, 1, 5]), None);
        assert_eq!(layout.read(&[0; 10]), None);
        let mut mapped = [0_u8; 16];
        mapped[10..].copy_from_slice(&[0xff, 0xff, 127, 0, 0, 1]);
        assert!(is_loopback(&mapped));
    }

    #[test]
    fn every_send_and_receive_has_its_way() {
        for id in PROVIDER.events {
            assert!(way(*id).is_some(), "{id}");
        }
        assert_eq!(way(12), None);
    }

    /// Needs an administrator, as the service is. GitHub's machines run as one; elsewhere it says
    /// why it did not run.
    #[test]
    fn bytes_sent_to_another_computer_are_counted_for_this_process() {
        use std::{net::UdpSocket, time::Duration};
        let mut net = match Net::start() {
            Ok(net) => net,
            Err(why @ Why::AccessDenied) => {
                eprintln!("not run: {why:?}");
                return;
            }
            Err(why) => panic!("{why:?}"),
        };
        // An address for documentation. UDP needs no answer, so the bytes leave anyway.
        let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
        for _ in 0..20 {
            let _ = socket.send_to(&[0xA5; 500], "192.0.2.1:9");
        }
        std::thread::sleep(Duration::from_secs(3));
        let taken = net.take();
        eprintln!("{} events, {} lost", taken.events, taken.lost);
        let [_, sent] = taken
            .bytes
            .get(&std::process::id())
            .copied()
            .unwrap_or_default();
        assert!(sent >= 500, "{taken:?}");
    }
}
