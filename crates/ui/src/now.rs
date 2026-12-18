//! What the page Now shows, made from a snapshot (`system.md` 7 to 9): the sentence, the block of
//! words under it, "Also", and the five readings of the foot strip. The pictures follow.

use tasklumen_core::model::{Ratio, Snapshot, Why};
use tasklumen_core::rules::{
    ActionId, Arg, ArgName, Args, Basis, Confidence, SettingsLink, Verdict, VerdictState,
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

/// The finding in a few words for the title bar (`system.md` 5.2), longest first: with the app,
/// then without it. Whoever shows them takes the first that fits, and none if none does.
pub(crate) fn short(snapshot: Option<&Snapshot>, texts: &Texts) -> Vec<String> {
    let verdict = verdict(snapshot);
    let headline = verdict.headline.as_ref().filter(|_| !verdict.ended);
    let args = headline
        .map(|finding| finding.args.clone())
        .unwrap_or_default();
    let what = texts.marked(verdict.short().name(), &args).plain();
    let app = headline.and_then(|finding| {
        let arg = finding.args.get(tasklumen_core::rules::ArgName::App)?;
        let likely = finding
            .subject
            .is_some_and(|subject| subject.level() == tasklumen_core::rules::Level::Likely);
        let id = if likely {
            "short-with-app-likely"
        } else {
            "short-with-app"
        };
        texts.text(
            id,
            &[
                ("what", tasklumen_i18n::Value::Text(what.clone())),
                ("app", tasklumen_i18n::Value::Text(texts.arg(arg))),
            ],
        )
    });
    app.into_iter().chain([what]).collect()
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

/// The picture beside the block of words (`system.md` 8). The geometry of the stroke that joins the
/// lit words to their column follows; here the lit column stands first and the words carry the line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Chart {
    /// Forms A, M and N: apps side by side, in one scale.
    Columns(Vec<Bar>),
    /// Form B: one reading over the last minute, newest at the end.
    Series {
        /// From 0 to 1 of the full height. `None`: no reading in that second.
        values: Vec<Option<f32>>,
        /// The line from which it counts, from 0 to 1, with its words.
        limit: Option<(f32, String)>,
        now: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bar {
    pub(crate) name: String,
    pub(crate) value: String,
    /// From 0 to 1 of the tallest.
    pub(crate) height: f32,
    pub(crate) lit: bool,
    /// Free memory, or what would be good: drawn as an outline.
    pub(crate) hollow: bool,
}

/// Whether the picture is drawn as outlines only: early, or ended (`system.md` 8.5).
pub(crate) fn outlined(verdict: &Verdict) -> bool {
    verdict.early || verdict.ended
}

pub(crate) fn chart(snapshot: Option<&Snapshot>, texts: &Texts) -> Option<Chart> {
    use tasklumen_core::rules::{BarName, Picture};
    let verdict = verdict(snapshot);
    let lights = verdict.state == VerdictState::Finding;
    let proof = verdict.proof.as_ref()?;
    let text = |id: &str| texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
    let bar = |name: String, arg: &Arg, lit: bool, hollow: bool| Bar {
        name,
        value: texts.arg(arg),
        height: size(arg).unwrap_or(0.),
        lit,
        hollow,
    };
    let mut bars = match &proof.picture {
        Picture::None => return None,
        Picture::Apps {
            bars,
            others,
            no_app,
            free,
            ..
        } => {
            // At most four apps get a column with their name (`system.md` 8.2). The others join the
            // bundle with their values, so that the labels add up to the total.
            const NAMED: usize = 4;
            let mut drawn: Vec<Bar> = bars
                .iter()
                .take(NAMED)
                .map(|found| {
                    let name = match &found.name {
                        BarName::App(title) => texts.title(title),
                        BarName::WindowsUpdate => text("title-windows-update"),
                        BarName::WindowsSecurity => text("title-windows-security"),
                    };
                    bar(name, &found.value, lights && found.lit, false)
                })
                .collect();
            // Apps without a column of their own, and memory of no app, are one bundle.
            let unnamed = bars.iter().skip(NAMED).map(|found| &found.value);
            let bundle = others
                .iter()
                .chain(no_app)
                .chain(unnamed)
                .try_fold(None::<Arg>, |total, next| match total {
                    None => Some(Some(next.clone())),
                    Some(total) => sum(&total, next).map(Some),
                })
                .flatten();
            if let Some(bundle) = bundle {
                let only_no_app = others.is_none() && bars.len() <= NAMED;
                let name = if only_no_app {
                    text("now-no-app")
                } else {
                    text("now-others")
                };
                drawn.push(bar(name, &bundle, false, false));
            }
            if let Some(free) = free {
                drawn.push(bar(text("now-free"), free, false, true));
            }
            drawn
        }
        Picture::Pair { now, good } => vec![
            bar(String::new(), now, lights, false),
            bar(text("now-recommended"), good, false, true),
        ],
        Picture::Full { now, total } => vec![
            bar(String::new(), now, lights, false),
            bar(text("now-in-all"), total, false, true),
        ],
        Picture::Series {
            signal,
            values,
            now,
            limit,
            ..
        } => {
            let full = match now {
                Arg::Share(_) => 1.,
                _ => {
                    values
                        .iter()
                        .flatten()
                        .copied()
                        .chain(limit.as_ref().and_then(size))
                        .fold(0., f32::max)
                        * 1.1
                }
            };
            let full = if full > 0. { full } else { 1. };
            let limit = limit.as_ref().and_then(|limit| {
                let at = size(limit)? / full;
                let value = Value::Text(texts.arg(limit));
                let signal = format!("{signal:?}").to_lowercase();
                let id = match limit {
                    Arg::Latency(_) => "line-slow",
                    Arg::Bits(_) | Arg::Speed(_) => "line-full",
                    _ if signal.contains("interrupt") => "line-interrupts",
                    _ if signal.contains("perf") || signal.contains("speed") => "line-normal-speed",
                    _ => "line-busy",
                };
                let words = texts.text(id, &[("limit", value)]).unwrap_or_default();
                Some((at.clamp(0., 1.), words))
            });
            return Some(Chart::Series {
                values: values
                    .iter()
                    .map(|value| value.map(|value| (value / full).clamp(0., 1.)))
                    .collect(),
                limit,
                now: texts.arg(now),
            });
        }
    };
    // One scale for all: the tallest is full height.
    let tallest = bars.iter().map(|bar| bar.height).fold(0., f32::max);
    if tallest <= 0. {
        return None;
    }
    for bar in &mut bars {
        bar.height /= tallest;
    }
    Some(Chart::Columns(bars))
}

/// The size of a value, to compare it with others of the same kind.
fn size(arg: &Arg) -> Option<f32> {
    Some(match arg {
        Arg::Bytes(bytes) => *bytes as f32,
        Arg::Speed(value) | Arg::Bits(value) | Arg::Latency(value) => *value,
        Arg::Share(share) => share.get(),
        Arg::Count(count) => *count as f32,
        _ => return None,
    })
}

fn sum(a: &Arg, b: &Arg) -> Option<Arg> {
    Some(match (a, b) {
        (Arg::Bytes(a), Arg::Bytes(b)) => Arg::Bytes(a + b),
        (Arg::Speed(a), Arg::Speed(b)) => Arg::Speed(a + b),
        (Arg::Share(a), Arg::Share(b)) => Arg::Share(Ratio::try_from(a.get() + b.get()).ok()?),
        _ => return None,
    })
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
