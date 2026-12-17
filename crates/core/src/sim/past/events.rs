//! What stands out in the past: what the rules found, and hard work that was no trouble.

use super::{
    BLOCK, Invented, Seen,
    groups::Use,
    times::{DAY, MINUTE, is_weekend, overlap, range},
};
use crate::{
    history::{Metric, Past, StoredVerdict, TimeRange, UserMark},
    model::Ratio,
    rules::{Arg, ArgName, Args, VariantId},
    sim::pc::{GIB, MIB},
};

#[derive(Clone, Debug)]
pub(super) struct Event {
    pub(super) time: TimeRange,
    /// Those that do it, as places in the list of all groups.
    pub(super) who: Vec<usize>,
    pub(super) effect: Effect,
    /// What the program said about it, and how much it counted.
    said: Option<(VariantId, f32)>,
    /// It said so only in the last seconds.
    last_s: Option<i64>,
    user: Option<UserMark>,
    /// The program stopped while it was still true.
    cut_off: bool,
}

/// What is different while it lasts.
#[derive(Clone, Debug, Default)]
pub(super) struct Effect {
    /// What each of those that do it uses on top of a usual day.
    pub(super) uses: Use,
    /// Their memory grows evenly until the end. Otherwise it is there at once.
    grows: bool,
    /// Their work for the processor gives way to everybody else.
    pub(super) low: bool,
    /// Nothing comes through the network.
    pub(super) offline: bool,
    /// What changes for the PC apart from that.
    pub(super) pc: Vec<(Metric, f64)>,
}

impl Event {
    fn new(time: TimeRange, who: &[usize], effect: Effect) -> Self {
        Self {
            time,
            who: who.to_vec(),
            effect,
            said: None,
            last_s: None,
            user: None,
            cut_off: false,
        }
    }
}

impl Effect {
    /// What each of them uses, on average over the part of the event that lies in `time`.
    pub(super) fn uses_in(&self, event: TimeRange, time: TimeRange) -> Use {
        let mut uses = self.uses;
        if self.grows {
            // The mean of a straight line is its height in the middle.
            let middle = (event.start.max(time.start) + event.end.min(time.end)) as f64 / 2.0;
            uses.memory *= (middle - event.start as f64) / (event.end - event.start) as f64;
        }
        uses
    }
}

/// Where in the past something can happen.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// As near as possible to so many days before the story.
    Around(f64),
    /// The same, but when the program has just started.
    AtAStart(f64),
    /// And this one when it stops.
    AtAnEnd(f64),
}

/// Nothing else that the rules say happens so shortly before or after it.
const APART: i64 = 10 * MINUTE;

impl Invented {
    /// Only once: at first there must be no events.
    pub(super) fn add_events(&mut self) {
        self.add_findings();
        self.add_hard_work();
        self.events.sort_by_key(|event| event.time.start);
    }

    /// Bytes per second that the disk of Windows can do: an SSD, and a hard disk. In MiB.
    fn rate(&self, ssd: f64, hard_disk: f64) -> f64 {
        MIB as f64 * self.on_a_disk(ssd, hard_disk)
    }

    fn on_a_disk(&self, ssd: f64, hard_disk: f64) -> f64 {
        if self.machine.latency_ms > 1.0 {
            hard_disk
        } else {
            ssd
        }
    }

    /// The first one that exists on this PC, by its name or its key.
    fn first_of(&self, names: &[&str]) -> Vec<usize> {
        let is_it = |name: &str| {
            let mut groups = self.groups.iter();
            groups.position(|group| *group.name == *name || group.key.as_str() == name)
        };
        names
            .iter()
            .find_map(|name| is_it(name))
            .into_iter()
            .collect()
    }

    /// The apps that start with Windows.
    fn starters(&self) -> Vec<usize> {
        let groups = self.groups.iter().enumerate();
        let starters = groups.filter(|(_, group)| {
            group.is_app() && group.opened.is_none() && group.usual != Use::default()
        });
        starters.map(|(place, _)| place).collect()
    }

    fn add_findings(&mut self) {
        use Place::{Around, AtAStart, AtAnEnd};
        use VariantId as V;
        let installed = self.machine.installed;
        let makes_videos =
            self.first_of(&["Lanternfish Video", "Paperlark Studio", "Northwind Browser"]);
        let browser = self.first_of(&["Northwind Browser"]);
        let busy_up_to = |goal: f64, usual: &Seen| (goal - usual.get(Metric::Cpu)).max(0.1);

        // Somebody who looks at the last hour sees this one.
        let io = self.rate(7.0, 4.0);
        self.find(
            V::CpuNamed,
            50.7,
            &makes_videos,
            Around(0.0155),
            200,
            |usual| Effect {
                uses: Use {
                    cpu: busy_up_to(0.92, usual),
                    io,
                    ..Use::default()
                },
                ..Effect::default()
            },
        );

        let installer = self.first_of(&["Windows Modules Installer Worker"]);
        let io = self.rate(38.0, 16.0);
        let busy = (Metric::DiskBusy, self.on_a_disk(0.12, 0.6));
        self.find(
            V::UpdateInstalling,
            47.3,
            &installer,
            Around(0.11),
            14 * MINUTE,
            |_| Effect {
                uses: Use {
                    cpu: 0.35,
                    memory: 310.0 * MIB as f64,
                    io,
                    ..Use::default()
                },
                pc: vec![busy],
                ..Effect::default()
            },
        );

        let event = self.find(
            V::MemLowNamed,
            81.0,
            &browser,
            Around(1.1),
            22 * MINUTE,
            |usual| {
                let more = usual.get(Metric::MemAvailable) - 0.035 * installed;
                Effect {
                    uses: Use {
                        memory: more.max(0.0),
                        ..Use::default()
                    },
                    pc: vec![(Metric::Paging, 0.3)],
                    ..Effect::default()
                }
            },
        );
        if let Some(event) = event {
            event.user = Some(UserMark::ActionUsed);
        }

        // Without the service nobody can say who it was.
        let variant = if self.machine.service_since.is_some() {
            V::DiskBusyNamed
        } else {
            V::DiskBusy
        };
        let backup = self.first_of(&["Saltmarsh Backup", "Harbor Sync", "Northwind Browser"]);
        let io = self.rate(110.0, 46.0);
        let wait = (Metric::DiskLatency, self.on_a_disk(21.0, 40.0));
        let event = self.find(variant, 54.0, &backup, AtAnEnd(2.0), 11 * MINUTE, |_| {
            Effect {
                uses: Use {
                    cpu: 0.04,
                    io,
                    ..Use::default()
                },
                pc: vec![(Metric::DiskBusy, 0.94), wait],
                ..Effect::default()
            }
        });
        if let Some(event) = event {
            event.cut_off = true;
        }

        // The rules found nothing, and the user did not agree.
        let event = self.find(V::UnsureNormal, 0.0, &[], Around(3.2), 0, |_| {
            Effect::default()
        });
        if let Some(event) = event {
            event.user = Some(UserMark::StillSlow);
        }

        let scanner = self.first_of(&["svc:WinDefend"]);
        let io = self.rate(140.0, 30.0);
        let busy = (Metric::DiskBusy, self.on_a_disk(0.2, 0.7));
        self.find(V::AvScan, 54.6, &scanner, Around(5.3), 31 * MINUTE, |_| {
            Effect {
                uses: Use {
                    cpu: 0.34,
                    io,
                    ..Use::default()
                },
                pc: vec![busy],
                ..Effect::default()
            }
        });

        let leaks = self.first_of(&["Fernwhistle Chat", "Northwind Browser"]);
        let event = self.find(
            V::MemGrowingHours,
            32.0,
            &leaks,
            Around(8.2),
            180 * MINUTE,
            |usual| {
                let left = usual.get(Metric::MemAvailable);
                Effect {
                    uses: Use {
                        memory: (0.18 * installed).min(0.6 * left),
                        ..Use::default()
                    },
                    grows: true,
                    ..Effect::default()
                }
            },
        );
        if let Some(event) = event {
            event.last_s = Some(45 * MINUTE);
        }

        let starters = self.starters();
        if starters.len() >= 4 {
            let starts = self.start_work(0.8);
            self.find(V::StartupBusy, 44.0, &starters, AtAStart(12.4), 160, |_| {
                starts
            });
        }

        if self.machine.battery {
            self.find(
                V::ThrottlePower,
                60.6,
                &makes_videos,
                Around(16.2),
                8 * MINUTE,
                |usual| Effect {
                    uses: Use {
                        cpu: busy_up_to(0.66, usual),
                        ..Use::default()
                    },
                    pc: vec![(Metric::CpuLimit, -0.45)],
                    ..Effect::default()
                },
            );
        }

        let event = self.find(V::NetOffline, 40.5, &[], Around(19.3), 2 * BLOCK, |_| {
            Effect {
                offline: true,
                ..Effect::default()
            }
        });
        if let Some(event) = event {
            // Two whole blocks, so that the steps inside still add up to them.
            let begins = event.time.start.div_euclid(BLOCK) * BLOCK;
            event.time = range(begins, begins + 2 * BLOCK);
        }

        let hangs = self.first_of(&["Brightacre Sheets", "Tidewater Mail", "Northwind Browser"]);
        self.find(V::HungNamed, 66.5, &hangs, Around(23.2), 25, |_| {
            Effect::default()
        });

        let mut many: Vec<usize> = (0..self.groups.len()).collect();
        many.retain(|place| self.groups[*place].is_app() && self.groups[*place].usual.cpu > 0.0);
        let cpu = |place: &usize| self.groups[*place].usual.cpu;
        many.sort_by(|one, other| cpu(other).total_cmp(&cpu(one)));
        many.truncate(6);
        if many.len() >= 4 {
            let each = 1.0 / many.len() as f64;
            self.find(V::CpuMany, 54.0, &many, Around(26.8), 6 * MINUTE, |usual| {
                Effect {
                    uses: Use {
                        cpu: busy_up_to(0.92, usual) * each,
                        ..Use::default()
                    },
                    ..Effect::default()
                }
            });
        }
    }

    /// What everything that starts with Windows does at first: all together `share` of the processor.
    fn start_work(&self, share: f64) -> Effect {
        let each = 1.0 / self.starters().len().max(1) as f64;
        Effect {
            uses: Use {
                cpu: share * each,
                io: self.rate(90.0, 24.0) * each,
                ..Use::default()
            },
            pc: vec![(Metric::DiskBusy, self.on_a_disk(0.2, 0.85))],
            ..Effect::default()
        }
    }

    /// What the user wanted, and what happens every day. The rules have nothing to say about it.
    fn add_hard_work(&mut self) {
        for run in self.times.runs.clone() {
            let time = range(run.start, run.start + 95);
            self.work(time, &self.starters(), self.start_work(0.4));
        }
        let meeting = self.first_of(&["Brackenlight Meetings"]);
        let mut game = self.first_of(&["Marshlight Racers"]);
        if self.machine.graphics.unwrap_or_default() == 0.0 {
            game.clear();
        }
        let mut build = self.first_of(&["Ironwren Build"]);
        if self.first_of(&["Mossgate Code"]).is_empty() {
            build.clear();
        }
        for part in self.times.measured.clone() {
            let dice = self.noise.named("work").of(part.start as u64);
            let day = part.start.div_euclid(DAY);
            let long = |place, from: f64, to: f64| (dice.between(place, from, to) * 60.0) as i64;

            let evening = part.end > day * DAY + 1140 * MINUTE;
            if (evening || is_weekend(day)) && dice.at(0) < 0.55 {
                let end = part.end - long(1, 12.0, 25.0);
                let effect = Effect {
                    uses: Use {
                        cpu: 0.27,
                        memory: 5.3 * GIB as f64,
                        io: self.rate(5.0, 5.0),
                        gpu: 0.88,
                        net: 60.0 * 1024.0,
                    },
                    pc: vec![(Metric::GpuMemory, 5.8 * GIB as f64)],
                    ..Effect::default()
                };
                self.work(range(end - long(2, 50.0, 110.0), end), &game, effect);
            }
            if !is_weekend(day) && dice.at(3) < 0.7 {
                let begins = day * DAY + 600 * MINUTE;
                let effect = Effect {
                    uses: Use {
                        cpu: 0.9 / self.machine.processors,
                        memory: 340.0 * MIB as f64,
                        gpu: 0.11,
                        net: 350.0 * 1024.0,
                        ..Use::default()
                    },
                    ..Effect::default()
                };
                self.work(
                    range(begins, begins + long(4, 24.0, 47.0)),
                    &meeting,
                    effect,
                );
            }
            for number in 0..dice.number(5) % 4 {
                let inside = dice.between(10 + number, 0.05, 0.9);
                let begins = part.start + (inside * (part.end - part.start) as f64) as i64;
                let effect = Effect {
                    uses: Use {
                        cpu: 0.74,
                        memory: 1.6 * GIB as f64,
                        io: self.rate(60.0, 25.0),
                        ..Use::default()
                    },
                    low: true,
                    ..Effect::default()
                };
                self.work(
                    range(begins, begins + long(20 + number, 1.5, 8.0)),
                    &build,
                    effect,
                );
            }
        }
    }

    /// Does nothing if nobody is there to do it, or if there is no room for it.
    fn work(&mut self, time: TimeRange, who: &[usize], effect: Effect) {
        let recent = time.end > self.start - APART;
        if who.is_empty() || recent || !self.is_measured(time) || !self.is_free(time, MINUTE) {
            return;
        }
        self.events.push(Event::new(time, who, effect));
    }

    /// Adds something that the rules found, if there is room for it. `effect` is told how the PC is
    /// without it.
    fn find(
        &mut self,
        variant: VariantId,
        score: f32,
        who: &[usize],
        place: Place,
        seconds: i64,
        effect: impl FnOnce(&Seen) -> Effect,
    ) -> Option<&mut Event> {
        let needs_somebody = variant.args().contains(&ArgName::App);
        if who.is_empty() && needs_somebody {
            return None;
        }
        let time = self.room(place, seconds)?;
        self.events.push(Event::new(time, who, Effect::default()));
        let usual = self.seen_at(time.start.midpoint(time.end));
        let event = self.events.last_mut()?;
        event.effect = effect(&usual);
        event.said = Some((variant, score));
        Some(event)
    }

    fn room(&self, place: Place, seconds: i64) -> Option<TimeRange> {
        let (Place::Around(days) | Place::AtAStart(days) | Place::AtAnEnd(days)) = place;
        let wanted = self.start - (days * DAY as f64) as i64;
        let in_part = |part: &TimeRange| {
            let run = self.times.runs[self.times.run_at(*part)?];
            let begins = match place {
                Place::Around(_) => {
                    let last = part.end - BLOCK - seconds;
                    (wanted - seconds / 2).min(last).max(part.start + BLOCK)
                }
                Place::AtAStart(_) if part.start == run.start => run.start,
                Place::AtAnEnd(_) if part.end == run.end => run.end - seconds,
                _ => return None,
            };
            Some(range(begins, begins + seconds))
        };
        let rooms = self.times.measured.iter().filter_map(in_part);
        let rooms = rooms.filter(|time| self.is_measured(*time) && self.is_free(*time, APART));
        let rooms = rooms.filter(|time| time.end < self.start - APART);
        let far = |time: &TimeRange| (time.start - wanted).abs();
        rooms.min_by_key(far).filter(|time| far(time) < 3 * DAY)
    }

    /// Whether something was measured from the beginning to the end.
    fn is_measured(&self, time: TimeRange) -> bool {
        let mut parts = self.times.measured.iter();
        parts.any(|part| part.start <= time.start && time.end <= part.end)
    }

    fn is_free(&self, time: TimeRange, apart: i64) -> bool {
        let time = range(time.start - apart, time.end + apart);
        let mut events = self.events.iter();
        events.all(|event| overlap(event.time, time) == 0)
    }

    /// The state of the PC in one second in which something was measured.
    fn seen_at(&self, second: i64) -> Seen {
        let block = self.block(second.div_euclid(BLOCK) * BLOCK);
        let block = block.expect("somebody measured then");
        self.seen(&block, range(second, second + 1), &self.evenly())
    }

    pub(super) fn verdicts(&self) -> Vec<Past> {
        let events = self.events.iter();
        let verdict = |event: &Event| {
            let (variant, score) = event.said?;
            let names_it = variant.args().contains(&ArgName::App);
            let who = event.who.first().filter(|_| names_it);
            let who = who.map(|who| &self.groups[*who]);
            let TimeRange { start, end } = event.time;
            Some(StoredVerdict {
                t_start: event.last_s.map_or(start, |seconds| end - seconds),
                t_end: (!event.cut_off).then_some(end),
                rule: variant.rule(),
                variant,
                app: who.map(|group| (group.key.clone(), group.name.clone())),
                args: self.args(event, variant),
                score,
                user: event.user,
            })
        };
        let mut verdicts: Vec<StoredVerdict> = events.filter_map(verdict).collect();
        verdicts.sort_by_key(|verdict| verdict.t_start);
        verdicts.into_iter().map(Past::Verdict).collect()
    }

    /// The numbers in the sentence are those that the charts show for that time.
    fn args(&self, event: &Event, variant: VariantId) -> Args {
        use ArgName as N;
        use VariantId as V;
        let time = event.time;
        let pc = self.seen_at(time.start.midpoint(time.end));
        let uses = |pc: &Seen| {
            let who = event.who.first().map(|who| pc.groups[*who]);
            who.unwrap_or_default()
        };
        let app = uses(&pc);
        let share =
            |part: f64| Arg::Share(Ratio::of(part, 1.0).into_value().unwrap_or(Ratio::ZERO));
        let bytes = |size: f64| Arg::Bytes(size as u64);
        let count = Arg::Count(event.who.len() as u32);
        match variant {
            V::CpuNamed => [
                (N::Pct, share(pc.get(Metric::Cpu))),
                (N::Share, share(app.cpu)),
            ]
            .into(),
            V::CpuMany => [(N::Pct, share(pc.get(Metric::Cpu))), (N::Count, count)].into(),
            V::MemLowNamed => [
                (N::Free, bytes(pc.get(Metric::MemAvailable))),
                (N::Total, bytes(self.machine.installed)),
                (N::Size, bytes(app.memory)),
            ]
            .into(),
            V::MemGrowingHours => [
                (N::From, bytes(uses(&self.seen_at(time.start)).memory)),
                (N::To, bytes(uses(&self.seen_at(time.end - 1)).memory)),
                (
                    N::Hours,
                    Arg::Hours(((time.end - time.start) / (60 * MINUTE)) as u32),
                ),
            ]
            .into(),
            V::DiskBusyNamed => [(N::Speed, Arg::Speed(app.io as f32))].into(),
            V::UpdateInstalling | V::AvScan => [(N::Pct, share(app.cpu))].into(),
            V::ThrottlePower => [(N::Pct, share(pc.get(Metric::CpuLimit)))].into(),
            V::StartupBusy => [(N::Count, count)].into(),
            _ => Args::default(),
        }
    }
}
