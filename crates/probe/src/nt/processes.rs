//! The list of all processes.
//!
//! Each entry begins with a fixed part. After it come one record for each thread, then a part that
//! newer versions of Windows add, then the name.

use super::{Block, Buffer, Pair, bytes, query};
use crate::win::OrWhy;
use std::{collections::HashMap, mem, sync::Arc};
use tasklumen_core::model::{
    IoTotals, Mono, ProcClass, ProcId, Sig, Ticks, Why,
    raw::{RawProc, RawProcs, RawTransfer},
};
use windows::Wdk::System::SystemInformation::{SYSTEM_INFORMATION_CLASS, SystemProcessInformation};

/// How long the fixed part is.
const FIXED: usize = 0x100;

/// Where things are in the fixed part.
mod fixed {
    pub(super) const NEXT: usize = 0x00;
    pub(super) const THREADS: usize = 0x04;
    pub(super) const WS_PRIVATE: usize = 0x08;
    pub(super) const HARD_FAULTS: usize = 0x10;
    pub(super) const CYCLES: usize = 0x18;
    pub(super) const CREATED: usize = 0x20;
    pub(super) const USER: usize = 0x28;
    pub(super) const KERNEL: usize = 0x30;
    pub(super) const NAME_LENGTH: usize = 0x38;
    pub(super) const NAME_ADDRESS: usize = 0x40;
    pub(super) const BASE_PRIORITY: usize = 0x48;
    pub(super) const PID: usize = 0x50;
    pub(super) const PARENT: usize = 0x58;
    pub(super) const HANDLES: usize = 0x60;
    pub(super) const SESSION: usize = 0x64;
    pub(super) const FAULTS: usize = 0x80;
    pub(super) const WS_PEAK: usize = 0x88;
    pub(super) const WS: usize = 0x90;
    pub(super) const PAGED_POOL: usize = 0xA0;
    pub(super) const NONPAGED_POOL: usize = 0xB0;
    pub(super) const COMMIT: usize = 0xC8;
    pub(super) const READ_OPS: usize = 0xD0;
    pub(super) const WRITE_OPS: usize = 0xD8;
    pub(super) const OTHER_OPS: usize = 0xE0;
    pub(super) const READ: usize = 0xE8;
    pub(super) const WRITE: usize = 0xF0;
    pub(super) const OTHER: usize = 0xF8;
}

/// Where things are in the record of a thread.
mod thread {
    pub(super) const KERNEL: usize = 0x00;
    pub(super) const USER: usize = 0x08;
    pub(super) const CREATED: usize = 0x10;
    pub(super) const NUMBER: usize = 0x30;
    pub(super) const STATE: usize = 0x44;
    pub(super) const WAITS_FOR: usize = 0x48;
    /// Both the state "waiting" and the reason "suspended".
    pub(super) const SUSPENDED: u32 = 5;
}

/// Where things are in the part that newer versions add.
mod extra {
    pub(super) const DISK_READ: usize = 0x00;
    pub(super) const DISK_WRITTEN: usize = 0x08;
    pub(super) const FLAGS: usize = 0x30;
    pub(super) const JOB: usize = 0x160;
    pub(super) const NUMBER: usize = 0x168;
    /// All of it, as it is today.
    pub(super) const SIZE: usize = 0x170;
    /// What was there from the beginning: the disk counters and the flags.
    pub(super) const FIRST_PART: usize = 0x38;
}

/// The kernel has the same list in two kinds, which differ in the records of the threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Plain,
    /// It costs more. It is asked for only if the plain one says nothing about the disk.
    Extended,
}

impl Kind {
    const fn class(self) -> SYSTEM_INFORMATION_CLASS {
        match self {
            Self::Plain => SystemProcessInformation,
            // `SystemExtendedProcessInformation`
            Self::Extended => SYSTEM_INFORMATION_CLASS(57),
        }
    }

    const fn thread_size(self) -> usize {
        match self {
            Self::Plain => 0x50,
            Self::Extended => 0x88,
        }
    }
}

/// How much of the added part this version of Windows has. It grew in its middle, so only its size
/// tells what is where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extra {
    None,
    FirstPart,
    All,
}

impl Extra {
    const fn of(size: usize) -> Self {
        match size {
            extra::SIZE => Self::All,
            extra::FIRST_PART.. => Self::FirstPart,
            _ => Self::None,
        }
    }

    const fn size(self) -> usize {
        match self {
            Self::None => 0,
            Self::FirstPart => extra::FIRST_PART,
            Self::All => extra::SIZE,
        }
    }
}

/// One process in the list.
#[derive(Clone, Copy, Debug)]
struct Entry<'a> {
    /// Where it begins in the list.
    place: usize,
    bytes: Block<'a>,
    /// The whole list, because the name can be anywhere in it.
    list: Block<'a>,
    thread_size: usize,
    threads: usize,
    /// Where the part after the threads begins.
    after_threads: usize,
}

impl<'a> Entry<'a> {
    fn at(list: Block<'a>, place: usize, kind: Kind) -> Option<(Self, Option<usize>)> {
        let rest = list.rest(place)?;
        let threads = usize::try_from(rest.u32(fixed::THREADS)?).ok()?;
        let thread_size = kind.thread_size();
        let after_threads = threads.checked_mul(thread_size)?.checked_add(FIXED)?;
        let next = usize::try_from(rest.u32(fixed::NEXT)?).ok()?;
        let length = if next == 0 { rest.len() } else { next };
        if length < after_threads {
            return None;
        }
        let entry = Self {
            place,
            bytes: rest.part(0, length)?,
            list,
            thread_size,
            threads,
            after_threads,
        };
        let next = (next > 0).then(|| place.checked_add(next));
        Some((entry, next.flatten()))
    }

    fn pid(self) -> Option<u32> {
        u32::try_from(self.bytes.u64(fixed::PID)?).ok()
    }

    /// The idle process and the kernel have the time of the start of Windows here, which is not
    /// when they were created. Everybody counts them from 0.
    fn id(self) -> Option<ProcId> {
        let pid = self.pid()?;
        let start = match pid {
            0 | 4 => 0,
            _ => self.bytes.u64(fixed::CREATED)?,
        };
        Some(ProcId { pid, start })
    }

    fn name(self) -> Option<Arc<str>> {
        let length = self.bytes.u16(fixed::NAME_LENGTH)?;
        let address = self.bytes.u64(fixed::NAME_ADDRESS)?;
        let name = self.list.text(address, length.into())?;
        (!name.is_empty()).then(|| name.into())
    }

    /// User and kernel time together.
    fn used(self) -> Option<u64> {
        let user = self.bytes.u64(fixed::USER)?;
        user.checked_add(self.bytes.u64(fixed::KERNEL)?)
    }

    fn extra(self, has: Extra) -> Option<Block<'a>> {
        self.bytes.part(self.after_threads, has.size())
    }

    /// The name comes right after the added part, so it shows how long that is.
    fn extra_size(self) -> Option<usize> {
        let name = self.bytes.offset_of(self.bytes.u64(fixed::NAME_ADDRESS)?)?;
        name.checked_sub(self.after_threads)
    }

    fn threads(self) -> Option<impl ExactSizeIterator<Item = Block<'a>>> {
        self.bytes.entries(FIXED, self.threads, self.thread_size)
    }

    fn is_suspended(self) -> bool {
        let is_suspended = |record: Block<'_>| {
            record.u32(thread::STATE) == Some(thread::SUSPENDED)
                && record.u32(thread::WAITS_FOR) == Some(thread::SUSPENDED)
        };
        self.threads > 0
            && self
                .threads()
                .is_some_and(|mut threads| threads.all(is_suspended))
    }
}

/// Which thread it is, and how much time it has used.
fn thread_time(record: Block<'_>) -> Option<((u64, u64), u64)> {
    let number = record.u64(thread::NUMBER)?;
    let created = record.u64(thread::CREATED)?;
    let used = record
        .u64(thread::KERNEL)?
        .checked_add(record.u64(thread::USER)?)?;
    Some(((number, created), used))
}

/// Calls `each` for every entry. `None`: something in the list makes no sense. Then nothing of it
/// is used, because nobody knows where the mistake began.
fn walk<'a>(
    list: Block<'a>,
    kind: Kind,
    mut each: impl FnMut(Entry<'a>) -> Option<()>,
) -> Option<()> {
    let mut place = Some(0);
    while let Some(start) = place {
        let (entry, next) = Entry::at(list, start, kind)?;
        each(entry)?;
        place = next;
    }
    Some(())
}

/// What is kept of a process until the next list.
#[derive(Clone, Debug)]
struct Known {
    name: Arc<str>,
    used: u64,
    /// Where it is in the list.
    place: usize,
}

/// Asks the kernel for the list and reads it.
#[derive(Debug, Default)]
pub(crate) struct ProcessList {
    /// The list before is kept, to see which thread of each process was the busiest since then.
    lists: Pair,
    kind: Kind,
    /// Found out with the first list. It cannot change while Windows runs.
    extra: Option<Extra>,
    /// The processes of the last good list, and when it was read.
    known: HashMap<ProcId, Known>,
    read_at: Option<Mono>,
    /// For the threads of one process.
    threads: HashMap<(u64, u64), u64>,
}

impl ProcessList {
    /// It allocates only for processes that are new, and it waits for nobody.
    pub(crate) fn read(&mut self, now: Mono) -> Result<RawProcs, Why> {
        let kind = self.kind;
        self.lists.fill(now, |buffer| query(kind.class(), buffer))?;
        if self.extra.is_none() {
            self.extra = Some(self.look_for_extra(now)?);
        }
        let lists = mem::take(&mut self.lists);
        let procs = self.understand(lists.newer(), lists.older(), now);
        self.lists = lists;
        procs
    }

    /// Finds out what this version of Windows tells, and takes the kind of list that tells more.
    fn look_for_extra(&mut self, now: Mono) -> Result<Extra, Why> {
        let own = std::process::id();
        let plain = extra_of(self.lists.newer(), Kind::Plain, own).ok_or(Why::SourceFailed)?;
        if plain != Extra::None {
            return Ok(plain);
        }
        let mut other = Pair::default();
        let extended = Kind::Extended;
        if other
            .fill(now, |buffer| query(extended.class(), buffer))
            .is_ok()
            && let Some(more @ (Extra::FirstPart | Extra::All)) =
                extra_of(other.newer(), extended, own)
        {
            self.lists = other;
            self.kind = extended;
            return Ok(more);
        }
        Ok(Extra::None)
    }

    fn understand(
        &mut self,
        newer: Block<'_>,
        older: Block<'_>,
        now: Mono,
    ) -> Result<RawProcs, Why> {
        let has = self.extra.unwrap_or(Extra::None);
        let kind = self.kind;
        // If this list makes no sense, the next one has nothing to be compared with.
        let before = mem::take(&mut self.known);
        let since = self.read_at.take();
        let wall = since.map(|since| now.since(since).as_nanos().div_euclid(100));
        let mut procs = RawProcs {
            rows: Vec::with_capacity(before.len().saturating_add(16)),
            threads_since: since,
            ..RawProcs::default()
        };
        let mut known = HashMap::with_capacity(before.len().saturating_add(16));
        walk(newer, kind, |entry| {
            let id = entry.id()?;
            if id.pid == 0 {
                procs.idle_cycles = entry.bytes.u64(fixed::CYCLES)?;
                return Some(());
            }
            let used = entry.used()?;
            let past = before.get(&id);
            let busiest = wall.and_then(|wall| {
                let spent = used.saturating_sub(past.map_or(0, |past| past.used));
                // To look at all threads of all processes costs too much. If a process used little,
                // its busiest thread used no more than that.
                if u128::from(spent).saturating_mul(4) < wall {
                    return Some(spent);
                }
                let past = match past {
                    Some(past) => Some(Entry::at(older, past.place, kind)?.0),
                    None => None,
                };
                self.busiest_thread(entry, past)
            });
            let name = match past {
                Some(past) => past.name.clone(),
                None => entry
                    .name()
                    .unwrap_or_else(|| format!("PID {}", id.pid).into()),
            };
            let extra = entry.extra(has);
            let number = extra.filter(|_| has == Extra::All);
            procs.last_number = procs
                .last_number
                .max(number.and_then(|extra| extra.u64(extra::NUMBER)));
            procs.rows.push(row(
                entry,
                id,
                name.clone(),
                busiest.map(Ticks),
                has,
                extra,
            )?);
            let place = entry.place;
            known.insert(id, Known { name, used, place });
            Some(())
        })
        .ok_or(Why::SourceFailed)?;
        if procs.rows.is_empty() {
            return Err(Why::SourceFailed);
        }
        self.known = known;
        self.read_at = Some(now);
        Ok(procs)
    }

    /// What the busiest thread of a process used since the list before.
    fn busiest_thread(&mut self, entry: Entry<'_>, past: Option<Entry<'_>>) -> Option<u64> {
        self.threads.clear();
        if let Some(past) = past {
            self.threads.extend(past.threads()?.filter_map(thread_time));
        }
        // A thread that was not there before began with nothing.
        let before = |thread| self.threads.get(&thread).copied().unwrap_or_default();
        entry
            .threads()?
            .filter_map(thread_time)
            .map(|(thread, used)| used.saturating_sub(before(thread)))
            .max()
    }
}

/// How much the list says, seen at a process that is certainly in it.
fn extra_of(list: Block<'_>, kind: Kind, own: u32) -> Option<Extra> {
    let mut found = None;
    walk(list, kind, |entry| {
        if entry.pid() == Some(own) {
            // A name that is somewhere else tells nothing, so nothing of the part is used.
            found = Some(entry.extra_size().map_or(Extra::None, Extra::of));
        }
        Some(())
    })?;
    found
}

fn row(
    entry: Entry<'_>,
    id: ProcId,
    name: Arc<str>,
    busiest_thread: Option<Ticks>,
    has: Extra,
    extra: Option<Block<'_>>,
) -> Option<RawProc> {
    let bytes = entry.bytes;
    let transfer = |extra: Block<'_>| {
        Some(RawTransfer {
            read: extra.u64(extra::DISK_READ)?,
            write: extra.u64(extra::DISK_WRITTEN)?,
        })
    };
    let flags = extra.and_then(|extra| extra.u32(extra::FLAGS));
    let job = extra.and_then(|extra| extra.u32(extra::JOB));
    Some(RawProc {
        id,
        // A number that does not fit belongs to nobody.
        parent_pid: u32::try_from(bytes.u64(fixed::PARENT)?).unwrap_or_default(),
        name,
        class: class(id, flags),
        session: bytes.u32(fixed::SESSION)?,
        base_priority: i8::try_from(bytes.i32(fixed::BASE_PRIORITY)?).ok()?,
        threads: u32::try_from(entry.threads).ok()?,
        handles: bytes.u32(fixed::HANDLES)?,
        cycles: bytes.u64(fixed::CYCLES)?,
        user: Ticks(bytes.u64(fixed::USER)?),
        kernel: Ticks(bytes.u64(fixed::KERNEL)?),
        busiest_thread,
        suspended: entry.is_suspended(),
        ws: bytes.u64(fixed::WS)?,
        ws_private: bytes.u64(fixed::WS_PRIVATE)?,
        ws_peak: bytes.u64(fixed::WS_PEAK)?,
        commit: bytes.u64(fixed::COMMIT)?,
        paged_pool: bytes.u64(fixed::PAGED_POOL)?,
        nonpaged_pool: bytes.u64(fixed::NONPAGED_POOL)?,
        faults: bytes.u32(fixed::FAULTS)?,
        hard_faults: bytes.u32(fixed::HARD_FAULTS)?,
        io: IoTotals {
            read_ops: bytes.u64(fixed::READ_OPS)?,
            write_ops: bytes.u64(fixed::WRITE_OPS)?,
            other_ops: bytes.u64(fixed::OTHER_OPS)?,
            read: bytes.u64(fixed::READ)?,
            write: bytes.u64(fixed::WRITE)?,
            other: bytes.u64(fixed::OTHER)?,
        },
        disk: match has {
            Extra::None => Sig::Unavailable(Why::NotSupported),
            _ => Sig::from_option(extra.and_then(transfer), Why::SourceFailed),
        },
        job: match has {
            Extra::All => Sig::from_option(job, Why::SourceFailed),
            _ => Sig::Unavailable(Why::NotSupported),
        },
    })
}

/// The kernel marks the processes that have no program file, so their names need not be compared.
fn class(id: ProcId, flags: Option<u32>) -> ProcClass {
    if id.pid == 4 {
        return ProcClass::System;
    }
    // The first bit says something else, the next four are the kind.
    match flags.map(|flags| flags >> 1 & 0xF) {
        Some(2) => ProcClass::SecureSystem,
        Some(3) => ProcClass::MemoryCompression,
        Some(4) => ProcClass::Registry,
        _ => ProcClass::Program,
    }
}

/// Only who runs now, without the idle process.
pub(crate) fn running(now: Mono) -> Result<Vec<ProcId>, Why> {
    let mut buffer = Buffer::default();
    let list = buffer.fill(now, |buffer| query(Kind::Plain.class(), buffer))?;
    let mut ids = Vec::new();
    walk(list, Kind::Plain, |entry| {
        ids.extend(entry.id().filter(|id| id.pid != 0));
        Some(())
    })
    .ok_or(Why::SourceFailed)?;
    Ok(ids)
}

/// The program file of the process that has this number now, as the kernel writes it. `None`: it has
/// none. Nobody has to open the process for it, so it also works for those that nobody may open.
pub(crate) fn program_of(pid: u32) -> Result<Option<String>, Why> {
    /// Microsoft gives it this name: `SystemProcessIdInformation`.
    const PROGRAM: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(88);
    /// The longest text that such a record can describe.
    const LONGEST: u16 = u16::MAX - 1;
    let mut room = vec![0_u64; usize::from(LONGEST).div_ceil(8)];
    let address = room.as_mut_ptr();
    // The number, the length of the text, the size of its room, and where that is.
    let mut question = [
        u64::from(pid),
        u64::from(LONGEST) << 16,
        address.expose_provenance() as u64,
    ];
    let (status, _) = query(PROGRAM, &mut question);
    status.or_why()?;
    let length = Block::new(bytes(&question))
        .u16(8)
        .ok_or(Why::SourceFailed)?;
    let path = Block::new(bytes(&room)).text_at_start(length.into());
    let path = path.ok_or(Why::SourceFailed)?;
    Ok((!path.is_empty()).then_some(path))
}

#[cfg(test)]
mod tests;
