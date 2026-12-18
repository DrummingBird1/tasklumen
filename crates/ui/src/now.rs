//! What the page Now shows, made from a snapshot. Its final layout follows in `system.md` 7 to 9;
//! for now it is the sentence and the five readings.

use tasklumen_core::model::{Ratio, Snapshot, Why};
use tasklumen_core::rules::Verdict;
use tasklumen_i18n::{Sentence, Texts};

/// What stands where a value cannot be read (`system.md` 12).
pub(crate) const MISSING: &str = "—";

/// The sentence at the top: what the rules say, or "Checking" while they cannot say anything yet.
pub(crate) fn sentence(snapshot: Option<&Snapshot>, texts: &Texts) -> Sentence {
    let checking = Verdict::checking();
    let verdict = snapshot
        .and_then(|snapshot| snapshot.verdict.as_deref())
        .unwrap_or(&checking);
    texts.sentence(verdict.variant(), &verdict.args())
}

/// The five readings of the foot strip, each with its name: processor, memory, disk, network,
/// graphics.
pub(crate) fn readings(snapshot: Option<&Snapshot>, texts: &Texts) -> [(String, String); 5] {
    let units = texts.units();
    let name = |id: &str| texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
    let share =
        |value: Option<Ratio>| value.map_or(MISSING.to_owned(), |value| units.share(value.get()));
    let cpu = snapshot
        .and_then(|snapshot| snapshot.cpu.data.value())
        .and_then(|cpu| cpu.total.value().copied());
    let memory = snapshot
        .and_then(|snapshot| snapshot.mem.data.value())
        .filter(|mem| mem.total > 0)
        .and_then(|mem| Ratio::try_from(1. - mem.available as f32 / mem.total as f32).ok());
    // The busiest disk and the busiest graphics card say whether something waits for them.
    let disk = snapshot
        .and_then(|snapshot| snapshot.disks.data.value())
        .and_then(|disks| busiest(disks.iter().map(|disk| disk.active.value().copied())));
    let gpu = snapshot
        .and_then(|snapshot| snapshot.gpus.data.value())
        .and_then(|gpus| busiest(gpus.iter().map(|gpu| gpu.load.value().copied())));
    let network = snapshot
        .and_then(|snapshot| snapshot.nics.data.value())
        .and_then(|nics| {
            let mut sum = 0.;
            for nic in nics.iter() {
                sum += nic.rx.value()? + nic.tx.value()?;
            }
            Some(sum)
        });
    [
        (name("resource-processor"), share(cpu)),
        (name("resource-memory"), share(memory)),
        (name("resource-disk"), share(disk)),
        (
            name("resource-network"),
            network.map_or(MISSING.to_owned(), |bytes| units.bits(bytes * 8.)),
        ),
        (name("resource-graphics"), share(gpu)),
    ]
}

/// `None` if there is none, or if one of them cannot be read: then nobody knows the highest.
fn busiest(values: impl Iterator<Item = Option<Ratio>>) -> Option<Ratio> {
    let mut highest: Option<Ratio> = None;
    for value in values {
        let value = value?;
        if highest.is_none_or(|highest| value > highest) {
            highest = Some(value);
        }
    }
    highest
}

/// The gate frame of `contracts.md` 5.3 shows the real list of processes, and the processor and the
/// memory as values. The sentence may still be "Checking".
pub(crate) fn has_real_data(snapshot: &Snapshot) -> bool {
    snapshot.procs.data.value().is_some()
        && snapshot
            .cpu
            .data
            .value()
            .is_some_and(|cpu| cpu.total.value().is_some())
        && snapshot.mem.data.value().is_some()
}

/// One of the three inputs of the gate frame cannot be read, so it will never come. Only waiting
/// for a second sample passes by itself.
pub(crate) fn cannot_have_real_data(snapshot: &Snapshot) -> bool {
    let fails = |why: Option<Why>| why.is_some_and(|why| why != Why::NotSampledYet);
    let cpu_total = snapshot.cpu.data.value().and_then(|cpu| cpu.total.why());
    fails(snapshot.procs.data.why())
        || fails(snapshot.mem.data.why())
        || fails(snapshot.cpu.data.why())
        || fails(cpu_total)
}
