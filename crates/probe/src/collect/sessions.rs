//! Who is signed in, and since when.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    rounds::Turn,
    shared::{Change, Role},
    win::{
        OrWhy, session_of,
        sessions::{self, Session},
    },
};
use tasklumen_core::model::{
    Collector, Row, SessionRow, Sig, SignalId, SignalSet, Why, raw::RawTick,
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Sessions,
    role: Role::Worker,
    rows: &[Row::Sessions, Row::Once],
    signals: SignalSet::of(&[SignalId::SessionSignin]),
    changes: &[Change::Sessions],
    early: false,
    on_bell: false,
    make: &|| Box::new(Sessions),
};

const SIGNIN: Source = Source::part(Collector::Sessions, 1);
const LIST: Source = Source::part(Collector::Sessions, 2);

struct Sessions;

impl Collect for Sessions {
    fn collect(&mut self, turn: &Turn<'_>) {
        if turn.due(Row::Once) {
            turn.put(RawTick {
                signin: turn.run(SIGNIN, signin),
                ..RawTick::default()
            });
        }
        if turn.due(Row::Sessions) {
            turn.put(RawTick {
                sessions: turn.run(LIST, read),
                ..RawTick::default()
            });
        }
    }
}

/// When the own user signed in, on the clock of [`tasklumen_core::model::ProcId::start`].
fn signin() -> Result<u64, Why> {
    let own = session_of(std::process::id()).or_why()?;
    sessions::times(own)?.signin.ok_or(Why::SourceFailed)
}

fn read() -> Result<Vec<SessionRow>, Why> {
    let own = session_of(std::process::id()).or_why()?;
    let row = |session: Session| {
        // Windows can refuse to tell about others.
        let times = sessions::times(session.id);
        let is_own = session.id == own;
        let idle = if is_own {
            sessions::own_idle()
        } else {
            times.and_then(|times| times.idle.ok_or(Why::NotSupported))
        };
        let client = sessions::client(session.id).and_then(|name| match name.is_empty() {
            true => Err(Why::NotSupported),
            false => Ok(name.into()),
        });
        SessionRow {
            id: session.id,
            state: session.state,
            own: is_own,
            user: Sig::Value(session.user.into()),
            signin: times
                .and_then(|times| times.signin.ok_or(Why::NotSupported))
                .into(),
            idle: idle.into(),
            client: client.into(),
        }
    };
    let all = sessions::sessions()?.into_iter();
    // The others are the session of the services and the ones that wait for somebody.
    Ok(all.filter(|one| !one.user.is_empty()).map(row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::own_process;

    #[test]
    fn whoever_runs_this_is_signed_in() {
        let own = session_of(std::process::id()).unwrap();
        let all = read().unwrap();
        // A service runs tests in the session of the services, where nobody is signed in.
        if own == 0 {
            return;
        }
        let row = all.iter().find(|row| row.own).unwrap();
        assert_eq!(row.id, own);
        let signin = signin().unwrap();
        assert_eq!(row.signin, Sig::Value(signin));
        assert!(signin < own_process().unwrap().start);
        assert!(row.idle.value().is_some());
    }
}
