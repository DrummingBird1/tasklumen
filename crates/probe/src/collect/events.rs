//! The few events of Windows that explain why a PC is slow.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    late::events::{Log, LogEntry},
    rounds::Turn,
    shared::{Change, Role},
    win::calendar,
};
use std::time::Duration;
use tasklumen_core::model::{
    Collector, Mono, Row, SignalId, SignalSet, SysEvent, Why,
    raw::{RawTick, Reading},
    unix_seconds,
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Events,
    role: Role::Watch,
    rows: &[Row::Push],
    signals: SignalSet::of(SignalId::EVENTS),
    changes: &[],
    early: false,
    // The log rings it: every subscription gets the bell of `probe-watch`, and is read in each turn
    // until nothing is left in it.
    on_bell: true,
    make: &|| Box::<Events>::default(),
};

/// Some events that one program writes.
struct Writer {
    signal: SignalId,
    provider: &'static str,
    events: &'static [u16],
}

struct Channel {
    name: &'static str,
    /// What happened longer ago says nothing about now.
    look_back: Duration,
    writers: &'static [Writer],
}

const HOUR: Duration = Duration::from_secs(60 * 60);
/// An update was installed.
const INSTALLED: u16 = 19;

const CHANNELS: [Channel; 3] = [
    Channel {
        name: "System",
        look_back: HOUR.saturating_mul(2),
        writers: &[
            Writer {
                signal: SignalId::EvUpdate,
                provider: "Microsoft-Windows-WindowsUpdateClient",
                events: &[43, INSTALLED, 20],
            },
            Writer {
                signal: SignalId::EvLowCommit,
                provider: "Microsoft-Windows-Resource-Exhaustion-Detector",
                events: &[2004],
            },
            Writer {
                signal: SignalId::EvFwLimit,
                provider: "Microsoft-Windows-Kernel-Processor-Power",
                events: &[37],
            },
        ],
    },
    Channel {
        name: "Microsoft-Windows-Windows Defender/Operational",
        look_back: HOUR.saturating_mul(24),
        writers: &[Writer {
            signal: SignalId::EvDefender,
            provider: "Microsoft-Windows-Windows Defender",
            events: &[1000, 1001, 1002],
        }],
    },
    Channel {
        name: "Microsoft-Windows-Kernel-Power/Thermal-Operational",
        look_back: HOUR.saturating_mul(2),
        writers: &[Writer {
            signal: SignalId::EvThermal,
            provider: "Microsoft-Windows-Kernel-Power",
            events: &[114],
        }],
    },
];

impl Channel {
    /// Which events, in the language of the event log.
    fn query(&self) -> String {
        let writers = self.writers.iter().map(|writer| {
            let events = writer.events.iter().map(|id| format!("EventID={id}"));
            let events = events.collect::<Vec<_>>().join(" or ");
            format!("(Provider[@Name='{}'] and ({events}))", writer.provider)
        });
        let writers = writers.collect::<Vec<_>>().join(" or ");
        let age = self.look_back.as_millis();
        format!("*[System[({writers}) and TimeCreated[timediff(@SystemTime) <= {age}]]]")
    }

    fn signal(&self, entry: &LogEntry) -> Option<SignalId> {
        let is_from = |writer: &&Writer| {
            writer.provider.eq_ignore_ascii_case(&entry.provider)
                && writer.events.contains(&entry.id)
        };
        Some(self.writers.iter().find(is_from)?.signal)
    }
}

/// The open logs, in the order of [`CHANNELS`].
#[derive(Default)]
struct Events([Option<Log>; 3]);

impl Collect for Events {
    fn collect(&mut self, turn: &Turn<'_>) {
        let parts = (1_u8..).step_by(2);
        for ((channel, log), part) in CHANNELS.iter().zip(&mut self.0).zip(parts) {
            let [opening, reading] =
                [part, part.saturating_add(1)].map(|part| Source::part(Collector::Events, part));
            let was_open = log.is_some();
            if turn.due(Row::Push) && !was_open {
                open(channel, log, opening, turn);
            }
            read(channel, log, reading, turn);
            if was_open && log.is_none() {
                // Somebody has emptied the log, for example. What comes twice counts once.
                open(channel, log, opening, turn);
                read(channel, log, reading, turn);
            }
        }
    }
}

fn open(channel: &Channel, log: &mut Option<Log>, source: Source, turn: &Turn<'_>) {
    let query = channel.query();
    let opened = turn.run(source, || {
        Log::open(channel.name, &query, ENTRY.role, turn.shared())
    });
    let Some(Reading { data, .. }) = opened else {
        return;
    };
    let state = data.as_ref().map(|_| ()).map_err(|why| *why);
    *log = data.ok();
    tell(channel, state, turn);
}

fn tell(channel: &Channel, state: Result<(), Why>, turn: &Turn<'_>) {
    let signals = channel.writers.iter().map(|writer| writer.signal);
    turn.put(RawTick {
        event_sources: signals.map(|signal| (signal, state.into())).collect(),
        ..RawTick::default()
    });
}

/// What came in since the last time.
fn read(channel: &Channel, log: &mut Option<Log>, source: Source, turn: &Turn<'_>) {
    let Some(opened) = log else { return };
    match turn.run(source, || opened.read()) {
        Some(Reading { data: Ok(new), .. }) => {
            let now = (turn.shared().clock.now(), calendar());
            let events: Vec<_> = new
                .iter()
                .filter_map(|entry| event(channel, entry, now))
                .collect();
            if events.iter().any(|event| event.event_id == INSTALLED) {
                turn.shared().report(Change::Updates);
            }
            if !events.is_empty() {
                turn.put(RawTick {
                    events,
                    ..RawTick::default()
                });
            }
        }
        Some(Reading { data: Err(why), .. }) => {
            *log = None;
            tell(channel, Err(why), turn);
        }
        // Another thread goes on with it.
        None => {}
    }
}

/// The time is set only here: later, the clock of Windows can be changed. `None` for what happened
/// before Windows started.
fn event(channel: &Channel, entry: &LogEntry, (now, calendar): (Mono, u64)) -> Option<SysEvent> {
    let age = calendar.saturating_sub(entry.time).div_euclid(10_000);
    Some(SysEvent {
        signal: channel.signal(entry)?,
        event_id: entry.id,
        at: Mono(now.0.checked_sub(age)?),
        unix_s: unix_seconds(entry.time),
        link: entry.link,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{shared::Shared, win::Clock};
    use std::sync::Arc;
    use tasklumen_core::model::{Arch, Speed, Statics};

    fn shared() -> Arc<Shared> {
        let statics = Statics::at_start(26_100, 0, Arch::X64, 4);
        Arc::new(Shared::new(Clock::Windows, statics, Speed::Normal).unwrap())
    }

    #[test]
    fn every_event_signal_has_a_log() {
        let all: Vec<_> = CHANNELS
            .iter()
            .flat_map(|channel| channel.writers)
            .map(|writer| writer.signal)
            .collect();
        assert_eq!(all.len(), SignalId::EVENTS.len());
        assert!(SignalId::EVENTS.iter().all(|signal| all.contains(signal)));
    }

    /// With a wrong query, Windows opens nothing. Not every PC has every log, and not everybody may
    /// read it.
    #[test]
    fn the_logs_of_this_pc_open_or_say_why_not() {
        let shared = shared();
        for channel in &CHANNELS {
            let log = Log::open(channel.name, &channel.query(), ENTRY.role, &shared);
            match log {
                Ok(log) => {
                    for entry in log.read().unwrap() {
                        assert!(channel.signal(&entry).is_some(), "{entry:?}");
                        let age = calendar().abs_diff(entry.time) / 10_000_000;
                        // Somebody could have set the clock, but not by much.
                        assert!(age <= channel.look_back.as_secs() + 60, "{entry:?}");
                    }
                    // Nothing is left, and it can be asked again.
                    log.read().unwrap();
                }
                Err(why) => {
                    assert!(channel.name != "System", "{why:?}");
                    assert_ne!(why, Why::SourceFailed, "{}", channel.name);
                }
            }
        }
        let missing = Log::open("Tasklumen-Missing/Operational", "*", ENTRY.role, &shared);
        assert_eq!(missing.err(), Some(Why::NotSupported));
    }

    #[test]
    fn the_time_of_an_event_is_counted_back_from_now() {
        let entry = |time| LogEntry {
            provider: "microsoft-windows-windowsupdateclient".into(),
            id: 43,
            time,
            link: Some(7),
        };
        let second = 10_000_000;
        let now = (Mono(60_000), 1_000 * second);
        let at = |time| Some(event(&CHANNELS[0], &entry(time * second), now)?.at);
        assert_eq!(at(990), Some(Mono(50_000)));
        assert_eq!(at(940), Some(Mono(0)));
        assert_eq!(at(939), None);
        // The clock was set back since then.
        assert_eq!(at(1_100), Some(Mono(60_000)));
        // Another program writes an event with the same number.
        let other = LogEntry {
            provider: "Somebody".into(),
            ..entry(990 * second)
        };
        assert_eq!(event(&CHANNELS[0], &other, now), None);
    }
}
