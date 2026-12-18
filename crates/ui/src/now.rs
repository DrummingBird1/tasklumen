//! What the page Now shows, made from a snapshot (`system.md` 7 to 9): the sentence, the block of
//! words under it, "Also", and the five readings of the foot strip. The pictures follow.

use tasklumen_core::model::{Ratio, Snapshot, Why};
use tasklumen_core::rules::{
    ActionId, ArgName, Args, Basis, Confidence, SettingsLink, Verdict, VerdictState,
};
use tasklumen_i18n::{Sentence, Texts, Value};

/// What stands where a value cannot be read (`system.md` 12).
pub(crate) const MISSING: &str = "—";

/// The verdict on the screen: that of the snapshot, or "Checking" while there is none.
pub(crate) fn verdict(snapshot: Option<&Snapshot>) -> Verdict {
    snapshot
        .and_then(|snapshot| snapshot.verdict.as_deref())
        .cloned()
        .unwrap_or_else(Verdict::checking)
}

/// The sentence at the top: what the rules say, or "Checking" while they cannot say anything yet.
pub(crate) fn sentence(snapshot: Option<&Snapshot>, texts: &Texts) -> Sentence {
    let verdict = verdict(snapshot);
    texts.sentence(verdict.variant(), &verdict.args())
}

/// The block of words under the sentence (`system.md` 7.4 and 8.5).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Block {
    /// Early or ended. It replaces the line "how sure".
    pub(crate) state: Option<String>,
    pub(crate) reason: Option<Sentence>,
    pub(crate) sure: Option<String>,
    /// While the rules are still checking: how many seconds of how many.
    pub(crate) progress: Option<(u32, u32)>,
    pub(crate) button: Option<Button>,
    pub(crate) note: Option<String>,
    /// The quiet link under the note.
    pub(crate) second: Option<String>,
    /// Less important findings, at most two. In `Calm` they stand in the place of the reason.
    pub(crate) also: Vec<Sentence>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Button {
    pub(crate) label: String,
    pub(crate) action: ActionId,
    /// Outlined if calm, early or ended; else filled.
    pub(crate) outlined: bool,
}

impl Button {
    /// The page of Windows settings that it opens, if it opens one.
    pub(crate) fn settings(&self) -> Option<SettingsLink> {
        match self.action {
            ActionId::OpenSettings(link) => Some(link),
            _ => None,
        }
    }
}

pub(crate) fn block(snapshot: Option<&Snapshot>, texts: &Texts) -> Block {
    let verdict = verdict(snapshot);
    let text =
        |id: &str, args: &[(&str, Value)]| texts.text(id, args).unwrap_or_else(|| id.to_owned());
    let number = |n: u32| Value::Number(f64::from(n));
    let mut block = Block::default();
    let headline_args = verdict.args();
    match verdict.state {
        VerdictState::Checking => {
            if let Some(Basis::Measured { s, of: Some(of) }) = verdict.basis {
                block.progress = Some((s.min(of), of));
            }
            return block;
        }
        VerdictState::Finding if verdict.early => {
            if let Some(Basis::Measured { s, of: Some(of) }) = verdict.basis {
                let args = [("count", number(s.min(of))), ("needed", number(of))];
                block.state = Some(text("sure-early", &args));
            } else {
                block.state = Some(text("label-early", &[]));
            }
        }
        VerdictState::Finding if verdict.ended => block.state = Some(text("label-ended", &[])),
        VerdictState::Finding => {
            let confidence = verdict.headline.as_ref().map(|finding| finding.confidence);
            block.sure = sure(verdict.basis, confidence, texts);
        }
        VerdictState::NotSure(_) => block.sure = sure(verdict.basis, None, texts),
        VerdictState::Calm => {}
    }
    if let Some(proof) = &verdict.proof {
        block.reason = Some(texts.marked(proof.reason.name(), &proof.args));
        block.second = proof
            .second
            .map(|action| button_label(action, &headline_args, texts));
    }
    if let Some(action) = verdict.action() {
        let outlined =
            matches!(verdict.state, VerdictState::Calm) || verdict.early || verdict.ended;
        block.button = Some(Button {
            label: button_label(action, &headline_args, texts),
            action,
            outlined,
        });
    }
    if let Some((note, args)) = verdict.note() {
        block.note = Some(texts.marked(note.name(), &args).plain());
    }
    block.also = verdict
        .also
        .iter()
        .map(|finding| texts.sentence(finding.variant, &finding.args))
        .collect();
    block
}

/// The label of a button or link. Asking an app to close names the app.
fn button_label(action: ActionId, headline: &Args, texts: &Texts) -> String {
    let app = headline.get(ArgName::App).cloned();
    let args: Args = app.into_iter().map(|app| (ArgName::App, app)).collect();
    texts.marked(action.label(), &args).plain()
}

/// "Very sure, measured for 45 seconds." (`proof.md` 4). Without a confidence: "Measured for …".
fn sure(basis: Option<Basis>, confidence: Option<Confidence>, texts: &Texts) -> Option<String> {
    let level = match confidence {
        Some(Confidence::High) => Some("high"),
        Some(Confidence::Medium) => Some("medium"),
        None => None,
    };
    let (id, count) = match (basis?, level) {
        (Basis::Reported, Some(level)) => (format!("sure-{level}-reported"), None),
        (Basis::Reported, None) => return None,
        (Basis::Measured { s, .. }, level) => {
            let (unit, count) = match s {
                0..120 => ("seconds", s),
                120..7200 => ("minutes", s / 60),
                _ => ("hours", s / 3600),
            };
            let id = match level {
                Some(level) => format!("sure-{level}-{unit}"),
                None => format!("measured-{unit}"),
            };
            (id, Some(count))
        }
    };
    let args: Vec<_> = count
        .map(|count| ("count", Value::Number(f64::from(count))))
        .into_iter()
        .collect();
    texts.text(&id, &args)
}

/// One cell of the foot strip (`system.md` 8.4).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reading {
    pub(crate) name: String,
    pub(crate) value: String,
    /// "12.2 GB of 16.0 GB", "18 ms".
    pub(crate) detail: Option<String>,
    /// How full the tube is, from 0 to 1.
    pub(crate) fill: Option<f32>,
}

/// The five readings of the foot strip: processor, memory, disk, network, graphics.
pub(crate) fn readings(snapshot: Option<&Snapshot>, texts: &Texts) -> [Reading; 5] {
    let units = texts.units();
    let name = |id: &str| texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
    let share = |id: &str, value: Option<Ratio>, detail: Option<String>| Reading {
        name: name(id),
        value: value.map_or(MISSING.to_owned(), |value| units.share(value.get())),
        detail,
        fill: value.map(Ratio::get),
    };
    let cpu = snapshot
        .and_then(|snapshot| snapshot.cpu.data.value())
        .and_then(|cpu| cpu.total.value().copied());
    let mem = snapshot
        .and_then(|snapshot| snapshot.mem.data.value())
        .filter(|mem| mem.total > 0);
    let memory =
        mem.and_then(|mem| Ratio::try_from(1. - mem.available as f32 / mem.total as f32).ok());
    let memory_detail = mem.map(|mem| {
        let used = mem.total.saturating_sub(mem.available);
        format!("{} / {}", units.bytes(used), units.bytes(mem.total))
    });
    // The busiest disk and the busiest graphics card say whether something waits for them.
    let disks = snapshot.and_then(|snapshot| snapshot.disks.data.value());
    let disk =
        disks.and_then(|disks| busiest(disks.iter().map(|disk| disk.active.value().copied())));
    let latency = disks.and_then(|disks| {
        disks
            .iter()
            .filter_map(|disk| disk.latency.value().copied())
            .reduce(f32::max)
    });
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
        share("resource-processor", cpu, None),
        share("resource-memory", memory, memory_detail),
        share("resource-disk", disk, latency.map(|ms| units.latency(ms))),
        Reading {
            name: name("resource-network"),
            value: network.map_or(MISSING.to_owned(), |bytes| units.bits(bytes * 8.)),
            detail: None,
            // How full needs the speed of the link, which comes with the page of the network.
            fill: None,
        },
        share("resource-graphics", gpu, None),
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

#[cfg(test)]
mod tests;
