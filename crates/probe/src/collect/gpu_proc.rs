//! What each process uses of the graphics cards.

use super::{Collect, Entry, gpu::engine_named};
use crate::{jobs::Source, late::counters::Counters, rounds::Turn, shared::Role};
use std::collections::HashMap;
use tasklumen_core::model::{
    Collector, GpuId, GpuInfo, Row, SignalId, SignalSet, Ticks, Why,
    raw::{RawGpuProc, RawGpuProcMem, RawTick},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::GpuProcesses,
    role: Role::Device,
    rows: &[Row::GpuProcess, Row::GpuProcessMemory],
    signals: SignalSet::of(&[SignalId::ProcGpu]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::<GpuProcesses>::default(),
};

const ENGINES: Source = Source::part(Collector::GpuProcesses, 1);
const MEMORY: Source = Source::part(Collector::GpuProcesses, 2);

/// They are opened when somebody needs them, and closed by [`Collect::rest`].
#[derive(Default)]
struct GpuProcesses {
    engines: Option<Counters>,
    memory: Option<Counters>,
}

impl Collect for GpuProcesses {
    fn collect(&mut self, turn: &Turn<'_>) {
        // Windows also counts the card that is only a program.
        let statics = turn.shared().statics();
        let cards = &statics.gpus;
        if turn.due(Row::GpuProcess) {
            turn.put(RawTick {
                gpu_procs: turn.run(ENGINES, || engines(&mut self.engines, cards)),
                ..RawTick::default()
            });
        }
        if turn.due(Row::GpuProcessMemory) {
            turn.put(RawTick {
                gpu_proc_mem: turn.run(MEMORY, || memory(&mut self.memory, cards)),
                ..RawTick::default()
            });
        }
    }

    fn rest(&mut self) {
        *self = Self::default();
    }
}

fn engines(kept: &mut Option<Counters>, cards: &[GpuInfo]) -> Result<Vec<RawGpuProc>, Why> {
    let counters = read(kept, &[r"\GPU Engine(*)\Utilization Percentage"], cards)?;
    let all = counters.instances(0)?;
    let rows = all.iter().map(|one| {
        let (place, rest) = Place::parse(&one.name)?;
        let (engine, kind) = rest.strip_prefix("_eng_")?.split_once("_engtype_")?;
        Some(RawGpuProc {
            pid: place.pid,
            gpu: place.gpu,
            // Engines of several cards that work as one have the same numbers.
            engine: place.part.checked_shl(16)? | engine.parse::<u16>().ok().map(u32::from)?,
            kind: engine_named(kind),
            running: ticks(one.value)?,
            clock: ticks(one.clock)?,
        })
    });
    understood(rows, |row| row.gpu, cards)
}

fn memory(kept: &mut Option<Counters>, cards: &[GpuInfo]) -> Result<Vec<RawGpuProcMem>, Why> {
    let names = [
        r"\GPU Process Memory(*)\Dedicated Usage",
        r"\GPU Process Memory(*)\Shared Usage",
    ];
    let counters = read(kept, &names, cards)?;
    let dedicated = counters.instances(0)?;
    // Both lists are from the same reading, so they have the same names.
    let shared: HashMap<_, _> = counters
        .instances(1)?
        .into_iter()
        .map(|one| (one.name, one.value))
        .collect();
    let rows = dedicated.iter().map(|one| {
        let (place, _) = Place::parse(&one.name)?;
        Some(RawGpuProcMem {
            pid: place.pid,
            gpu: place.gpu,
            dedicated: one.value.try_into().ok()?,
            shared: (*shared.get(&one.name)?).try_into().ok()?,
        })
    });
    understood(rows, |row| row.gpu, cards)
}

fn read<'a>(
    kept: &'a mut Option<Counters>,
    names: &[&str],
    cards: &[GpuInfo],
) -> Result<&'a mut Counters, Why> {
    if cards.is_empty() {
        // Nobody has looked for them yet, or there are none.
        return Err(Why::NotSampledYet);
    }
    let counters = match kept {
        Some(counters) => counters,
        None => kept.insert(Counters::open(names)?),
    };
    counters.read()?;
    Ok(counters)
}

/// Nobody has written down how these names look. If no name can be read, they have changed, and that
/// must not look as if nobody used the card.
fn understood<T>(
    rows: impl Iterator<Item = Option<T>>,
    card: impl Fn(&T) -> GpuId,
    cards: &[GpuInfo],
) -> Result<Vec<T>, Why> {
    let (mut known, mut unknown) = (Vec::new(), 0_usize);
    for row in rows {
        match row {
            Some(row) => known.push(row),
            None => unknown = unknown.saturating_add(1),
        }
    }
    if known.is_empty() && unknown > 0 {
        return Err(Why::SourceFailed);
    }
    known.retain(|row| cards.iter().any(|known| known.id == card(row)));
    Ok(known)
}

fn ticks(value: i64) -> Option<Ticks> {
    u64::try_from(value).ok().map(Ticks)
}

/// The beginning of a name: a process on a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    pid: u32,
    gpu: GpuId,
    /// 0, except for several cards that work as one.
    part: u32,
}

impl Place {
    /// `pid_4_luid_0x00000000_0x00011297_phys_0_eng_3_engtype_Copy`. Returns the rest too.
    fn parse(name: &str) -> Option<(Self, &str)> {
        let hex = |text: &str| u32::from_str_radix(text.strip_prefix("0x")?, 16).ok();
        let (pid, rest) = name.strip_prefix("pid_")?.split_once("_luid_")?;
        let (luid, rest) = rest.split_once("_phys_")?;
        let (high, low) = luid.split_once('_')?;
        let end = rest.find('_').unwrap_or(rest.len());
        let (part, rest) = rest.split_at_checked(end)?;
        let place = Self {
            pid: pid.parse().ok()?,
            gpu: GpuId(u64::from(hex(high)?) << 32 | u64::from(hex(low)?)),
            part: part.parse::<u8>().ok()?.into(),
        };
        Some((place, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_which_process_and_which_card() {
        let name = "pid_4_luid_0x00000001_0x00011297_phys_0_eng_13_engtype_Security_1";
        let (place, rest) = Place::parse(name).unwrap();
        let expected = Place {
            pid: 4,
            gpu: GpuId(0x1_0001_1297),
            part: 0,
        };
        assert_eq!((place, rest), (expected, "_eng_13_engtype_Security_1"));
        let memory = "pid_4_luid_0x00000001_0x00011297_phys_0";
        assert_eq!(Place::parse(memory).unwrap(), (expected, ""));
        for wrong in [
            "",
            "pid_",
            "pid_x_luid_0x0_0x0_phys_0",
            "pid_4_luid_0_0_phys_0",
        ] {
            assert_eq!(Place::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn names_that_nobody_understands_are_not_an_idle_card() {
        let read = |rows: Vec<Option<u64>>| understood(rows.into_iter(), |row| GpuId(*row), &[]);
        assert_eq!(read(vec![None]), Err(Why::SourceFailed));
        assert_eq!(read(vec![]), Ok(vec![]));
        // It is a card that nobody knows.
        assert_eq!(read(vec![None, Some(1)]), Ok(vec![]));
    }
}
