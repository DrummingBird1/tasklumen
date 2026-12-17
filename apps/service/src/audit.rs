//! What an administrator can read in the event log of Windows.
//!
//! So can every other signed-in user. That is why there are names and numbers in it, but no path
//! and no command line.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::time::Duration;
use tasklumen_ipc::ids::{Mono, ProcId};
use tasklumen_ipc::msg::{Action, ServiceOp, SessionOp, Target, TargetId, TargetResult};
use tasklumen_ipc::names::event::Event;
use tasklumen_ipc::win::sid::Sid;

/// One entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) event: Event,
    pub(crate) lines: Vec<(&'static str, String)>,
    /// Who has asked.
    pub(crate) user: Option<Sid>,
}

impl Record {
    pub(crate) fn new(event: Event) -> Self {
        Self {
            event,
            lines: Vec::new(),
            user: None,
        }
    }

    pub(crate) fn with(mut self, name: &'static str, value: impl Display) -> Self {
        self.lines.push((name, value.to_string()));
        self
    }

    /// The client that has asked.
    pub(crate) fn client(mut self, id: ProcId, user: Sid, session: u32) -> Self {
        self.user = Some(user);
        self.with("requested by", user)
            .with("client process", process(id))
            .with("session", session)
    }

    /// What somebody wants to touch.
    pub(crate) fn target(self, target: &Target) -> Self {
        let cut = if target.name.truncated { "…" } else { "" };
        let record = self.with("target", format_args!("{}{cut}", target.name.s.as_str()));
        match target.what {
            TargetId::Proc(id) => record.with("process", process(id)),
            TargetId::Session(id) => record.with("target session", id),
            TargetId::Service(_) | TargetId::Startup(..) => record,
        }
    }
}

/// A number alone does not say which process it was.
fn process(id: ProcId) -> String {
    format!("{} (started {})", id.pid, id.start)
}

pub(crate) fn action(action: &Action) -> String {
    match action {
        Action::EndProcess { .. } => "end a process".into(),
        Action::EndTree { .. } => "end a process and its children".into(),
        Action::Suspend { .. } => "suspend a process".into(),
        Action::Resume { .. } => "resume a process".into(),
        Action::SetPriority { class, .. } => format!("set the priority {class:?}"),
        Action::SetAffinity { group, mask, .. } => {
            format!("set the processors {mask:#x} of group {group}")
        }
        Action::SetEfficiency { on: true, .. } => "switch the efficiency mode on".into(),
        Action::SetEfficiency { on: false, .. } => "switch the efficiency mode off".into(),
        Action::Service { op, .. } => match op {
            ServiceOp::Start => "start a service".into(),
            ServiceOp::Stop => "stop a service".into(),
            ServiceOp::Restart => "restart a service".into(),
        },
        Action::Session { op, .. } => match op {
            SessionOp::Disconnect => "disconnect a session".into(),
            SessionOp::SignOff => "sign out a session".into(),
        },
        Action::StartupToggle { enabled: true, .. } => "enable a startup entry".into(),
        Action::StartupToggle { enabled: false, .. } => "disable a startup entry".into(),
    }
}

/// What came out of it: "Done", or for several targets how often what.
pub(crate) fn results(results: &[TargetResult]) -> String {
    let mut counts = BTreeMap::<String, usize>::new();
    for result in results {
        let count = counts.entry(format!("{:?}", result.outcome)).or_default();
        *count = count.saturating_add(1);
    }
    let texts: Vec<_> = counts
        .into_iter()
        .map(|(outcome, count)| match count {
            1 => outcome,
            count => format!("{outcome} ({count} times)"),
        })
        .collect();
    texts.join(", ")
}

/// Keeps somebody from filling the log with mistakes: one entry for each session, kind and second.
/// The next one says how many are missing.
#[derive(Debug, Default)]
pub(crate) struct Journal(HashMap<(u32, u16), Quiet>);

#[derive(Debug)]
struct Quiet {
    event: Event,
    since: Mono,
    left_out: u32,
}

impl Journal {
    const PAUSE: Duration = Duration::from_secs(1);
    const LEFT_OUT: &str = "similar entries left out";

    /// The entry, if it should be written.
    pub(crate) fn note(&mut self, now: Mono, session: u32, record: Record) -> Option<Record> {
        let event = record.event;
        let key = (session, event as u16);
        let quiet = self.0.get_mut(&key);
        if let Some(quiet) = quiet
            && now.since(quiet.since) < Self::PAUSE
        {
            quiet.left_out = quiet.left_out.saturating_add(1);
            return None;
        }
        let new = Quiet {
            event,
            since: now,
            left_out: 0,
        };
        let left_out = self.0.insert(key, new).map_or(0, |quiet| quiet.left_out);
        Some(match left_out {
            0 => record,
            left_out => record.with(Self::LEFT_OUT, left_out),
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Entries about what was left out when nothing came after it. Keeps the list short.
    pub(crate) fn rest(&mut self, now: Mono) -> Vec<Record> {
        let mut records = Vec::new();
        self.0.retain(|(session, _), quiet| {
            let is_over = now.since(quiet.since) >= Self::PAUSE;
            if is_over && quiet.left_out > 0 {
                let record = Record::new(quiet.event).with("session", session);
                records.push(record.with(Self::LEFT_OUT, quiet.left_out));
            }
            !is_over
        });
        records
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os::Name;
    use tasklumen_ipc::msg::{Outcome, Refusal, TargetCheck};

    #[test]
    fn mistakes_cannot_fill_the_log() {
        let mut journal = Journal::default();
        let mistake = || Record::new(Event::Protocol);
        let first = journal.note(Mono(0), 1, mistake());
        assert_eq!(first, Some(mistake()));
        for now in [0, 500, 999] {
            assert_eq!(journal.note(Mono(now), 1, mistake()), None);
        }
        // Another session and another kind of entry have their own second.
        assert!(journal.note(Mono(999), 2, mistake()).is_some());
        let refused = Record::new(Event::GrantRefused);
        assert!(journal.note(Mono(999), 1, refused).is_some());

        let next = journal.note(Mono(1000), 1, mistake());
        assert_eq!(next, Some(mistake().with(Journal::LEFT_OUT, 3)));
        assert_eq!(journal.note(Mono(1001), 1, mistake()), None);
        assert_eq!(journal.rest(Mono(1500)), []);
        let rest = journal.rest(Mono(2000));
        let expected = mistake().with("session", 1).with(Journal::LEFT_OUT, 1);
        assert_eq!(rest, [expected]);
        assert!(journal.is_empty());
    }

    #[test]
    fn an_entry_says_which_process_it_was_and_what_became_of_it() {
        let id = ProcId { pid: 8, start: 99 };
        let target = Target {
            what: TargetId::Proc(id),
            name: Name::new(&"x".repeat(1000)),
            check: TargetCheck::Ok,
        };
        let record = Record::new(Event::Action).target(&target);
        let expected = [
            ("target", format!("{}…", "x".repeat(768))),
            ("process", "8 (started 99)".to_owned()),
        ];
        assert_eq!(record.lines, expected);

        let result = |outcome| TargetResult {
            what: target.what,
            outcome,
        };
        assert_eq!(results(&[result(Outcome::Done)]), "Done");
        let several = [
            result(Outcome::Done),
            result(Outcome::Refused(Refusal::Critical)),
            result(Outcome::Done),
        ];
        assert_eq!(results(&several), "Done (2 times), Refused(Critical)");
    }
}
