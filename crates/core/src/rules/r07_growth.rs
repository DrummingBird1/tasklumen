//! An app takes more and more memory.

use super::{
    ActionId, Arg, ArgName, Args, Evidence, Picture, Proof, ReasonId, VariantId,
    attribution::App,
    candidate::{Candidate, Choice, Span, beyond_for, bytes, page},
    math::lin,
    reading::Now,
    thresholds::{Growth, MB},
};
use crate::model::{
    GroupId, Mono, Page, ProcClass, ProcId, ProcRow, ProcSnapshot, RowRef, SignalId,
};
use std::{cmp::Reverse, collections::VecDeque, sync::Arc};

/// What this rule looks at.
pub(super) const NEEDS: &[SignalId] = &[SignalId::MemTotal, SignalId::ProcCommit];

/// Follows single processes and not apps. Otherwise a browser that opens one tab after the other
/// would look like one program that never gives anything back.
#[derive(Clone, Debug, Default)]
pub(super) struct GrowthRule {
    /// Milliseconds since the last samples. Time in which nobody looked does not count, such as
    /// sleep.
    waited: u64,
    series: Vec<Series>,
    choice: Choice<ProcId>,
}

/// The memory of one process in bytes, as Windows promised it.
#[derive(Clone, Debug)]
struct Series {
    id: ProcId,
    group: GroupId,
    name: Arc<str>,
    /// The least of every ten minutes, the oldest one first. So memory that a program takes and
    /// gives back within this time does not count.
    blocks: VecDeque<f64>,
    /// The block that is not full yet: its least, and how many samples it has.
    least: f64,
    samples: usize,
    grown: Option<Grown>,
}

#[derive(Clone, Debug)]
struct Grown {
    since: Mono,
    /// The blocks in which it grew.
    values: Vec<f64>,
    /// The newest sample.
    to: f64,
    /// How much was needed for a time of this length.
    needed: f64,
    /// The last test still says so.
    goes_on: bool,
}

impl GrowthRule {
    const SAMPLE_MS: u64 = 60_000;
    /// More processes are not followed, only the largest ones.
    const MOST: usize = 64;

    /// Every process that keeps growing.
    pub(super) fn tick(&mut self, now: &Now<'_>) -> Vec<(ProcId, Candidate)> {
        if let (Some(sweep), Some(procs)) = (now.sweep(), now.frame.procs) {
            self.series.retain_mut(|one| {
                let row = procs.get(one.id);
                one.group = row.map_or(one.group, |row| row.group);
                row.is_some()
            });
            let turn = sweep.turn();
            self.waited += turn.at.0.saturating_sub(turn.counts_from().0);
            if self.waited >= Self::SAMPLE_MS {
                self.waited = (self.waited - Self::SAMPLE_MS).min(Self::SAMPLE_MS);
                self.sample(now, procs);
            }
        }
        let all = self.series.iter();
        all.filter_map(|one| Some((one.id, one.candidate(now)?)))
            .collect()
    }

    /// The one that is worth a sentence.
    pub(super) fn choose(
        &mut self,
        now: &Now<'_>,
        all: Vec<(ProcId, Candidate)>,
    ) -> Option<Candidate> {
        self.choice.of(&now.limits.rank, all)
    }

    fn sample(&mut self, now: &Now<'_>, procs: &ProcSnapshot) {
        let limits = &now.limits.r07;
        let counts = |row: &&ProcRow| {
            row.class == ProcClass::Program && row.commit as f64 >= limits.process_mb * MB
        };
        let mut rows: Vec<&ProcRow> = procs.rows.iter().filter(counts).collect();
        rows.sort_unstable_by_key(|row| (Reverse(row.commit), row.id));
        rows.truncate(Self::MOST);
        let mut before = std::mem::take(&mut self.series);
        self.series = rows
            .into_iter()
            .map(|row| {
                let place = before.iter().position(|one| one.id == row.id);
                let mut one = match place {
                    Some(place) => before.swap_remove(place),
                    None => Series::new(row),
                };
                one.add(now, row.commit as f64);
                one
            })
            .collect();
    }
}

impl Series {
    /// Of minutes.
    const BLOCK: usize = 10;
    /// How many blocks are compared, from one hour up to one day. All except the last block.
    const SPANS: [usize; 6] = [7, 13, 25, 49, 97, 144];
    const MOST: usize = 144;

    fn new(row: &ProcRow) -> Self {
        Self {
            id: row.id,
            group: row.group,
            name: row.name.clone(),
            blocks: VecDeque::new(),
            least: f64::INFINITY,
            samples: 0,
            grown: None,
        }
    }

    fn add(&mut self, now: &Now<'_>, commit: f64) {
        let limits = &now.limits.r07;
        if let Some(grown) = &mut self.grown {
            let gave_back = grown.last() - commit;
            if gave_back > limits.drop * grown.size() {
                self.grown = None;
            } else if grown.goes_on {
                grown.to = commit;
            }
        }
        self.least = self.least.min(commit);
        self.samples += 1;
        if self.samples < Self::BLOCK {
            return;
        }
        if self.blocks.len() == Self::MOST {
            self.blocks.pop_front();
        }
        self.blocks.push_back(self.least);
        self.least = f64::INFINITY;
        self.samples = 0;
        if let Some(installed) = now.mem.installed {
            self.test(now, installed, commit);
        }
    }

    /// The longest time in which it grew counts.
    fn test(&mut self, now: &Now<'_>, installed: f64, commit: f64) {
        let limits = &now.limits.r07;
        let blocks = &*self.blocks.make_contiguous();
        let lengths = Self::SPANS.iter().rev().map(|most| blocks.len().min(*most));
        let mut spans = lengths
            .filter(|length| *length >= Self::SPANS[0])
            .filter_map(|length| blocks.get(blocks.len() - length..));
        let longest = spans.find_map(|span| {
            let needed = needed(limits, installed, span.len());
            let first = now.clock.now.0.saturating_sub(minutes(span.len()) * 60_000);
            grows(limits, span, needed).then(|| Grown {
                since: Mono(first),
                values: span.to_vec(),
                to: commit,
                needed,
                goes_on: true,
            })
        });
        match (longest, &mut self.grown) {
            (Some(grown), _) => self.grown = Some(grown),
            (None, Some(grown)) if rises(blocks, limits.still * grown.size()) => {
                grown.goes_on = false;
            }
            (None, _) => self.grown = None,
        }
    }

    fn candidate(&self, now: &Now<'_>) -> Option<Candidate> {
        let limits = &now.limits.r07;
        let grown = self.grown.as_ref()?;
        // The memory of a process is its own, so nobody has to be compared with the others.
        let app = App::itself(now, self.group)?;
        let time = minutes(grown.values.len());
        let seconds = u32::try_from(time * 60).unwrap_or(u32::MAX);
        let minutes = u32::try_from(time).unwrap_or(u32::MAX);
        let (variant, time) = if minutes < 120 {
            let time = (ArgName::Minutes, Arg::Minutes(minutes));
            (VariantId::MemGrowingMinutes, time)
        } else {
            let time = (ArgName::Hours, Arg::Hours(minutes / 60));
            (VariantId::MemGrowingHours, time)
        };
        let args = Args::from([
            (ArgName::App, app.arg()),
            (ArgName::From, bytes(grown.first())),
            (ArgName::To, bytes(grown.to)),
            time,
        ]);
        let part = now.mem.installed.map(|installed| grown.size() / installed);
        let worse = lin(part?, limits.worst_from, limits.worst_to);
        let severity = limits.severity + limits.severity_more * worse;
        let span = Span::measured(grown.since, seconds);
        let details = page(Page::Details, None, Some(RowRef::Process(self.id)));
        let mut found = Candidate::new(variant, args, severity, limits.confidence, span)
            .opens(details)
            .about(now, &app)
            .closes(&app, ActionId::AskToReopen);
        found.evidence.push(Evidence::Process {
            id: self.id,
            name: self.name.clone(),
        });
        let (size, needed) = (bytes(grown.size()), bytes(grown.needed));
        let line = beyond_for(SignalId::ProcCommit, size, needed, seconds);
        found.evidence.push(line);
        let asks = found.asks_to_close();
        found.proof = Some(Proof {
            // Without an app that can close, only a restart of the PC gives it back.
            reason: if asks {
                ReasonId::MemGrowing
            } else {
                ReasonId::MemGrowingService
            },
            args: Args::default(),
            second: asks.then_some(details),
            picture: Picture::Series {
                signal: SignalId::ProcCommit,
                step_s: 60 * Self::BLOCK as u32,
                values: grown.values.iter().map(|it| Some(*it as f32)).collect(),
                now: bytes(grown.to),
                limit: None,
            },
        });
        Some(found)
    }
}

impl Grown {
    fn first(&self) -> f64 {
        self.values.first().copied().unwrap_or_default()
    }

    fn last(&self) -> f64 {
        self.values.last().copied().unwrap_or_default()
    }

    fn size(&self) -> f64 {
        self.last() - self.first()
    }
}

/// From the first one of these blocks to the last one.
fn minutes(blocks: usize) -> u64 {
    (blocks.saturating_sub(1) * Series::BLOCK) as u64
}

/// The least growth in this many blocks.
fn needed(limits: &Growth, installed: f64, blocks: usize) -> f64 {
    let between =
        |share: f64, least: f64, most: f64| (share * installed).min(most * MB).max(least * MB);
    let in_all = between(limits.share, limits.least_mb, limits.most_mb);
    let hour = between(limits.hour_share, limits.hour_least_mb, limits.hour_most_mb);
    in_all.max(hour * minutes(blocks) as f64 / 60.)
}

/// It became clearly more, all the time, not in one jump, and hardly anything was given back.
fn grows(limits: &Growth, blocks: &[f64], needed: f64) -> bool {
    let (Some(first), Some(last)) = (blocks.first(), blocks.last()) else {
        return false;
    };
    let growth = last - first;
    let is_more = *last >= limits.ratio * first || growth >= limits.large * needed;
    if growth < needed || !is_more {
        return false;
    }
    let half_hours = || blocks.iter().zip(blocks.iter().skip(HALF_HOUR));
    let pairs = half_hours().count();
    let rising = half_hours()
        .filter(|(before, after)| after > before)
        .count();
    let largest = half_hours().map(|(before, after)| after - before);
    let drops = blocks.iter().zip(blocks.iter().skip(1));
    rising as f64 >= limits.rising * pairs as f64
        && rises(blocks, limits.still * growth)
        && largest.fold(0., f64::max) <= limits.jump * growth
        && drops
            .map(|(before, after)| before - after)
            .fold(0., f64::max)
            <= limits.drop * growth
}

/// In blocks.
const HALF_HOUR: usize = 3;

/// In the last half hour it became more, by more than `still`. No program uses exactly the same
/// amount all the time.
fn rises(blocks: &[f64], still: f64) -> bool {
    let mut newest = blocks.iter().rev();
    let most = newest
        .by_ref()
        .take(HALF_HOUR)
        .fold(0., |most: f64, one| most.max(*one));
    newest.next().is_some_and(|before| most > before + still)
}
