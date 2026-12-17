//! The thread of one client. It waits for the client and for what others want to tell him, and it
//! never does anything that takes long.

use super::server::Shared;
use crate::hub::{Client, ConnId, Step};
use crate::outbox::{Mailbox, Next};
use crate::probe::Probe;
use std::os::windows::io::AsHandle;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tasklumen_ipc::frame::{Frame, Side};
use tasklumen_ipc::msg::Request;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::event::Event;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::server::channel::{Channel, Ended};
use tasklumen_ipc::win::server::{Pipe, identify, version_of_client};
use tasklumen_ipc::win::wait::wait_any;
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

/// Returns when the connection is over. `wake` is set after every change of the mailbox.
pub(super) fn run<P: Probe>(
    shared: &Arc<Shared<P>>,
    pipe: Pipe,
    id: ConnId,
    mailbox: &Mailbox,
    wake: &Event,
) {
    let ended = serve(shared, &pipe, id, mailbox, wake);
    if let Err(Ended::Protocol(mistake)) = ended {
        shared.hub.broke_the_rules(id, mistake);
    }
    // The end of the pipe is free before its place is.
    drop(pipe);
    shared.hub.left(id);
}

fn serve<P: Probe>(
    shared: &Arc<Shared<P>>,
    pipe: &Pipe,
    id: ConnId,
    mailbox: &Mailbox,
    wake: &Event,
) -> Result<(), Ended> {
    // From here on the number belongs to this process, as long as the connection lasts. If it was
    // somebody else's already, `identify` notices.
    let process = Process::open(pipe.client_process()?, PROCESS_ACCESS_RIGHTS(0))?;
    let process = Arc::new(process);
    let mut channel = Channel::new(pipe, Side::Server)?;
    let mut is_known = false;
    // Until then we do not listen to somebody who asks too often.
    let mut rest: Option<Instant> = None;
    loop {
        // First this: whatever comes from here on is seen below or wakes us again.
        wake.reset()?;
        // Somebody else may have got the pipe from this process. He has no business here.
        if mailbox.is_aborted() || !process.is_running()? {
            return Ok(());
        }
        if !channel.is_sending()? {
            match mailbox.next() {
                Next::Send(frame) => {
                    channel.send(frame)?;
                    continue;
                }
                Next::Wait => {}
                Next::Close => return Ok(()),
            }
        }
        let left = rest.map(|until| until.saturating_duration_since(Instant::now()));
        let left = left.filter(|left| !left.is_zero());
        if left.is_none()
            && let Some(frame) = channel.receive()?
        {
            rest = None;
            if is_known {
                let pause = answer(shared, id, &frame)?;
                rest = pause.and_then(|pause| Instant::now().checked_add(pause));
            } else {
                welcome(shared, pipe, &process, id, &frame)?;
                is_known = true;
            }
            continue;
        }

        let is_sending = channel.is_sending()?;
        let mut objects = vec![wake.as_handle(), process.as_handle()];
        if left.is_none() {
            objects.push(channel.readable());
        }
        if is_sending {
            objects.push(channel.sent());
        }
        wait_any(&objects, left)?;
    }
}

/// The first message. Only now Windows can say who has sent it.
fn welcome<P: Probe>(
    shared: &Shared<P>,
    pipe: &Pipe,
    process: &Arc<Process>,
    id: ConnId,
    frame: &Frame,
) -> Result<(), Ended> {
    let request: Request = frame.read()?;
    let peer = match identify(pipe, process) {
        Ok(peer) => peer,
        Err(error) => {
            shared.hub.broke_the_rules(id, error);
            return Ok(());
        }
    };
    let version = version_of_client(&shared.install, process, &[file::APP, file::CLI]);
    let client = Client {
        process: process.clone(),
        id: peer.process,
        user: peer.token.user,
        session: peer.token.session,
        sign_in: peer.token.logon,
        is_administrator: peer.has_administrator_rights(),
        is_tasklumen: version.is_some(),
    };
    shared.hub.welcome(id, client, frame.seq, &request);
    Ok(())
}

/// How long the client has to wait before we listen to him again.
fn answer<P: Probe>(
    shared: &Arc<Shared<P>>,
    id: ConnId,
    frame: &Frame,
) -> Result<Option<Duration>, Ended> {
    let request: Request = frame.read()?;
    match shared.hub.receive(id, frame.seq, &request) {
        Step::Next => {}
        Step::Rest(pause) => return Ok(Some(pause)),
        Step::Work(job) => {
            let (id, seq) = job.answers();
            let hub = shared.hub.clone();
            let started = shared.threads.start("work", move || hub.run(*job));
            if started.is_err() {
                shared.hub.give_up(id, seq);
            }
        }
    }
    Ok(None)
}
