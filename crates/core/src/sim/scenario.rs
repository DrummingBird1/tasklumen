//! A small language for what happens on a simulated PC. A scenario reads like a sentence:
//!
//! ```ignore
//! Scenario::on(Pc::laptop(), "a video is made in the background")
//!     .from(10, app("Lanternfish Video").takes_processor(0.92))
//!     .ends_with(VariantId::CpuNamed)
//! ```

use super::pc::{MIB, Pc};
use crate::{
    model::{EngineKind, GpuKind, SignalId, ThermalSample},
    rules::VariantId,
};
use std::ops::Range;

/// What happens on which PC, and what the rules have to say about it.
#[derive(Clone, Debug)]
pub struct Scenario {
    pub(super) name: &'static str,
    pub(super) pc: Pc,
    pub(super) steps: Vec<Step>,
    lasts_s: u64,
    headline: Option<VariantId>,
    also: Vec<VariantId>,
}

/// One deed and the seconds of the story in which it goes on.
#[derive(Clone, Debug)]
pub(super) struct Step {
    pub(super) seconds: Range<u64>,
    pub(super) deed: Deed,
}

impl Scenario {
    pub fn on(pc: Pc, name: &'static str) -> Self {
        Self {
            name,
            pc,
            steps: Vec::new(),
            lasts_s: 60,
            headline: None,
            also: Vec::new(),
        }
    }

    /// It begins at this second of the story and goes on for ever.
    pub fn from(self, second: u64, deed: Deed) -> Self {
        self.during(second..u64::MAX, deed)
    }

    /// It was already so when the story began.
    pub fn always(self, deed: Deed) -> Self {
        self.from(0, deed)
    }

    pub fn during(mut self, seconds: Range<u64>, deed: Deed) -> Self {
        self.steps.push(Step { seconds, deed });
        self
    }

    /// A report of Windows at this second.
    pub fn at(self, second: u64, report: Report) -> Self {
        self.during(second..second + 1, Deed(Act::Report(report, 0)))
    }

    /// A report of Windows that came so many seconds before the story began.
    pub fn earlier(self, seconds_ago: u64, report: Report) -> Self {
        self.during(0..1, Deed(Act::Report(report, seconds_ago)))
    }

    /// How many seconds the story needs to show what it is about. 60 if nothing is said.
    pub fn lasts(mut self, seconds: u64) -> Self {
        self.lasts_s = seconds;
        self
    }

    /// At the end this is the sentence on the screen.
    pub fn ends_with(mut self, headline: VariantId) -> Self {
        self.headline = Some(headline);
        self
    }

    /// At the end this stands in the line below.
    pub fn and_also(mut self, finding: VariantId) -> Self {
        self.also.push(finding);
        self
    }

    /// The same on a PC that is a little different.
    pub fn but_with(mut self, change: impl FnOnce(Pc) -> Pc) -> Self {
        self.pc = change(self.pc);
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn length_s(&self) -> u64 {
        self.lasts_s
    }

    /// What has to be the headline at the end.
    pub fn headline(&self) -> Option<VariantId> {
        self.headline
    }

    /// What has to stand in the line below it at the end.
    pub fn also(&self) -> &[VariantId] {
        &self.also
    }

    /// A normal situation: nothing may be reported, at no moment.
    pub fn is_quiet(&self) -> bool {
        self.headline.is_none() && self.also.is_empty()
    }
}

/// Something that somebody does, or how the PC is.
#[derive(Clone, Copy, Debug)]
pub struct Deed(pub(super) Act);

#[derive(Clone, Copy, Debug)]
pub(super) enum Act {
    Does(Actor, Doing),
    Disk(char, Pace),
    Space(char, u64),
    Report(Report, u64),
    /// Share of all processors.
    Interrupts(f64),
    /// Share of one processor.
    InterruptsOnOne(f64),
    /// Share of the full speed, and the reason as Windows gives it.
    Limit(f64, u32),
    BatterySaver,
    Offline,
    RestartPending,
    SentAgain(f64),
    /// Pages per second that come from the page file.
    Paging(f64),
    /// All apps together fill the memory until only this much is left.
    Filled(u64),
    Sleep,
    /// The calendar clock is wrong by so many seconds.
    Clock(i64),
    Hidden(SignalId),
    /// Somebody else signs in on this PC.
    AnotherPerson,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Doing {
    Runs,
    /// Share of all processors. With `low`, only what nobody else wants.
    Processor {
        share: f64,
        low: bool,
    },
    OneThread,
    Holds(u64),
    LeavesFree(u64),
    /// Share of what can be promised that is then promised.
    Promised(f64),
    /// Bytes in ten minutes.
    Grows {
        bytes: u64,
        jumps: bool,
    },
    /// Bytes per second.
    Disk {
        drive: char,
        read: f64,
        write: f64,
    },
    Cached(f64),
    Loopback(f64),
    /// Everything that the others send and receive goes through it.
    Carries,
    Graphics {
        on: GpuKind,
        engine: EngineKind,
        share: f64,
    },
    GraphicsMemoryFree(u64),
    /// Shares of the speed of the connection.
    Network {
        receive: f64,
        send: f64,
    },
    Hangs,
    Suspended,
    Debugged,
    InFront,
}

/// How a disk works.
#[derive(Clone, Copy, Debug)]
pub(super) enum Pace {
    /// Share of the time that it works, and milliseconds for one transfer.
    Busy(f64, f64),
    /// It works on something and nothing gets done.
    Stuck,
    /// One transfer in so many seconds.
    Every(u64),
}

/// Who does it: an app by its name, a part of Windows by its file, a service by its short name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Actor(pub(super) &'static str);

pub fn app(name: &'static str) -> Actor {
    Actor(name)
}

pub fn windows_part(file: &'static str) -> Actor {
    Actor(file)
}

/// The process in which this service runs.
pub fn service(name: &'static str) -> Actor {
    Actor(name)
}

fn mib(amount: f64) -> f64 {
    amount * MIB as f64
}

impl Actor {
    fn does(self, doing: Doing) -> Deed {
        Deed(Act::Does(self, doing))
    }

    /// It starts with the step and ends with it.
    pub fn runs(self) -> Deed {
        self.does(Doing::Runs)
    }

    pub fn takes_processor(self, share: f64) -> Deed {
        self.does(Doing::Processor { share, low: false })
    }

    /// Only what nobody else wants.
    pub fn takes_spare_processor(self, share: f64) -> Deed {
        self.does(Doing::Processor { share, low: true })
    }

    /// One of its threads never waits.
    pub fn keeps_one_thread_busy(self) -> Deed {
        self.does(Doing::OneThread)
    }

    pub fn holds_mib(self, amount: u64) -> Deed {
        self.does(Doing::Holds(amount * MIB))
    }

    /// It takes memory until only this much is left for everybody.
    pub fn fills_memory_up_to_mib(self, left: u64) -> Deed {
        self.does(Doing::LeavesFree(left * MIB))
    }

    /// It reserves memory, without using it, until this share of the limit is promised.
    pub fn reserves_up_to(self, share: f64) -> Deed {
        self.does(Doing::Promised(share))
    }

    /// So many MiB more every ten minutes.
    pub fn grows_by_mib(self, amount: u64) -> Deed {
        self.does(Doing::Grows {
            bytes: amount * MIB,
            jumps: false,
        })
    }

    /// The same, but all of it at once at the end of the ten minutes.
    pub fn grows_in_jumps_of_mib(self, amount: u64) -> Deed {
        self.does(Doing::Grows {
            bytes: amount * MIB,
            jumps: true,
        })
    }

    /// MiB per second.
    pub fn reads(self, drive: char, amount: f64) -> Deed {
        self.reads_and_writes(drive, amount, 0.0)
    }

    pub fn writes(self, drive: char, amount: f64) -> Deed {
        self.reads_and_writes(drive, 0.0, amount)
    }

    pub fn reads_and_writes(self, drive: char, read: f64, write: f64) -> Deed {
        self.does(Doing::Disk {
            drive,
            read: mib(read),
            write: mib(write),
        })
    }

    /// It reads what is still in memory, so that no disk has to move.
    pub fn reads_from_memory(self, amount: f64) -> Deed {
        self.does(Doing::Cached(mib(amount)))
    }

    /// It sends to a program on the same PC.
    pub fn talks_to_this_pc(self, amount: f64) -> Deed {
        self.does(Doing::Loopback(mib(amount)))
    }

    fn graphics(self, on: GpuKind, engine: EngineKind, share: f64) -> Deed {
        self.does(Doing::Graphics { on, engine, share })
    }

    pub fn takes_graphics(self, share: f64) -> Deed {
        self.graphics(GpuKind::Gpu, EngineKind::Graphics, share)
    }

    pub fn plays_video(self, share: f64) -> Deed {
        self.graphics(GpuKind::Gpu, EngineKind::VideoDecode, share)
    }

    /// On the processor for AI.
    pub fn takes_ai_processor(self, share: f64) -> Deed {
        self.graphics(GpuKind::Npu, EngineKind::Compute, share)
    }

    pub fn fills_graphics_memory_up_to_mib(self, left: u64) -> Deed {
        self.does(Doing::GraphicsMemoryFree(left * MIB))
    }

    /// A share of what the connection can do.
    pub fn downloads(self, share: f64) -> Deed {
        self.does(Doing::Network {
            receive: share,
            send: 0.0,
        })
    }

    pub fn uploads(self, share: f64) -> Deed {
        self.does(Doing::Network {
            receive: 0.0,
            send: share,
        })
    }

    /// Everything that the others send and receive goes through it, as through a VPN.
    pub fn carries_everything(self) -> Deed {
        self.does(Doing::Carries)
    }

    /// Its window no longer answers.
    pub fn hangs(self) -> Deed {
        self.does(Doing::Hangs)
    }

    /// Windows has put it to sleep.
    pub fn is_suspended(self) -> Deed {
        self.does(Doing::Suspended)
    }

    pub fn is_debugged(self) -> Deed {
        self.does(Doing::Debugged)
    }

    pub fn is_in_front(self) -> Deed {
        self.does(Doing::InFront)
    }
}

/// The disk with this drive.
#[derive(Clone, Copy, Debug)]
pub struct DiskWith(char);

pub fn disk(drive: char) -> DiskWith {
    DiskWith(drive)
}

impl DiskWith {
    /// The share of the time that it works, and how many milliseconds one transfer takes.
    pub fn is_busy(self, share: f64, latency_ms: f64) -> Deed {
        Deed(Act::Disk(self.0, Pace::Busy(share, latency_ms)))
    }

    /// Always busy, and nothing gets done.
    pub fn is_stuck(self) -> Deed {
        Deed(Act::Disk(self.0, Pace::Stuck))
    }

    pub fn does_one_transfer_in(self, seconds: u64) -> Deed {
        Deed(Act::Disk(self.0, Pace::Every(seconds)))
    }

    pub fn has_free_mib(self, amount: u64) -> Deed {
        Deed(Act::Space(self.0, amount * MIB))
    }
}

/// The PC as a whole.
#[derive(Clone, Copy, Debug)]
pub struct Whole;

pub fn pc() -> Whole {
    Whole
}

impl Whole {
    /// Drivers take this share of all processors.
    pub fn loses_to_interrupts(self, share: f64) -> Deed {
        Deed(Act::Interrupts(share))
    }

    /// Drivers take this share of one processor.
    pub fn loses_one_processor_to_interrupts(self, share: f64) -> Deed {
        Deed(Act::InterruptsOnOne(share))
    }

    pub fn is_slowed_by_heat(self, speed: f64) -> Deed {
        Deed(Act::Limit(speed, ThermalSample::HEAT))
    }

    pub fn is_slowed_by_power(self, speed: f64) -> Deed {
        Deed(Act::Limit(speed, ThermalSample::ELECTRICAL))
    }

    pub fn saves_battery(self) -> Deed {
        Deed(Act::BatterySaver)
    }

    pub fn is_offline(self) -> Deed {
        Deed(Act::Offline)
    }

    /// To finish an update.
    pub fn waits_for_a_restart(self) -> Deed {
        Deed(Act::RestartPending)
    }

    /// The share of what it sends that has to be sent again.
    pub fn sends_again(self, share: f64) -> Deed {
        Deed(Act::SentAgain(share))
    }

    /// All apps together take memory until only this much is left for everybody.
    pub fn is_full_up_to_mib(self, left: u64) -> Deed {
        Deed(Act::Filled(left * MIB))
    }

    /// So many pages per second come back from the page file.
    pub fn pages(self, per_second: f64) -> Deed {
        Deed(Act::Paging(per_second))
    }

    pub fn sleeps(self) -> Deed {
        Deed(Act::Sleep)
    }

    /// Somebody changes the calendar clock by so many seconds.
    pub fn has_its_clock_moved(self, seconds: i64) -> Deed {
        Deed(Act::Clock(seconds))
    }

    /// Somebody else signs in, and everybody else stays signed in.
    pub fn gets_another_person(self) -> Deed {
        Deed(Act::AnotherPerson)
    }

    /// Windows does not tell this value.
    pub fn hides(self, signal: SignalId) -> Deed {
        Deed(Act::Hidden(signal))
    }
}

/// An entry that Windows writes into its event log. `what` tells two updates or scans apart.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub(super) signal: SignalId,
    pub(super) event_id: u16,
    pub(super) what: u64,
}

const fn report(signal: SignalId, event_id: u16, what: u64) -> Report {
    Report {
        signal,
        event_id,
        what,
    }
}

pub fn update_begins(what: u64) -> Report {
    report(SignalId::EvUpdate, 43, what)
}

pub fn update_is_installed(what: u64) -> Report {
    report(SignalId::EvUpdate, 19, what)
}

pub fn scan_begins(what: u64) -> Report {
    report(SignalId::EvDefender, 1000, what)
}

pub fn scan_ends(what: u64) -> Report {
    report(SignalId::EvDefender, 1001, what)
}

/// Windows says that it runs out of memory that it can promise.
pub fn memory_runs_out() -> Report {
    report(SignalId::EvLowCommit, 2004, 0)
}
