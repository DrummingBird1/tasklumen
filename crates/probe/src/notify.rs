//! The thread with the hidden window that gets the reports of Windows.
//!
//! It reads nothing that can take time. It hands over the power mode, keeps [`Shared::screen`]
//! right, and tells the other threads what changed with [`Shared::report`].
//!
//! It is an ordinary window that is never shown, because a window only for messages would not get
//! what Windows tells all windows. Setup finds the running program by the name of its class, so the
//! name must stay as it is.

use crate::{
    options::Screen,
    shared::{Change, Role, Shared},
    win::{HiddenWindow, PowerModeReports, Report},
};
use std::{io, sync::Arc};
use tasklumen_core::model::{
    PowerMode, Why,
    raw::{RawTick, Reading},
};

pub(crate) const CLASS: &str = "Tasklumen.Notify";

/// `on_session_end` is called on this thread when the session ends.
pub(crate) fn start(shared: &Arc<Shared>, on_session_end: Box<dyn Fn() + Send>) -> io::Result<()> {
    let shared = shared.clone();
    Role::Notify.spawn(move || {
        shared.enlist(Role::Notify);
        // Without one of the two, the other one still works.
        let own = shared.clone();
        let window =
            HiddenWindow::open(CLASS, move |report| receive(&own, report, &on_session_end))
                .inspect_err(|error| log::error!("Windows reports nothing: {error}"))
                .ok();
        let own = shared.clone();
        let _power_mode = PowerModeReports::register(move |mode| hand_over(&own, Ok(mode)))
            .map_err(|why| hand_over(&shared, Err(why)));
        let bell = shared.bell(Role::Notify);
        while !shared.stopping() {
            match &window {
                Some(window) => window.serve(bell),
                None => drop(bell.wait(None)),
            }
        }
    })
}

fn receive(shared: &Shared, report: Report, on_session_end: &dyn Fn()) {
    let screen = shared.screen();
    match report {
        Report::SessionEnds => on_session_end(),
        Report::Disks => shared.report(Change::Disks),
        Report::Volumes => shared.report(Change::Volumes),
        Report::PowerSource => shared.report(Change::Power),
        Report::Sessions => shared.report(Change::Sessions),
        Report::Resumed => shared.report(Change::Resumed),
        Report::Locked(locked) => shared.set_screen(Screen { locked, ..screen }),
        Report::Dark(dark) => shared.set_screen(Screen { dark, ..screen }),
    }
}

fn hand_over(shared: &Shared, data: Result<PowerMode, Why>) {
    let at = shared.clock.now();
    shared.put(RawTick {
        power_mode: Some(Reading { at, data }),
        ..RawTick::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::tests::shared;
    use std::cell::Cell;

    #[test]
    fn every_report_reaches_who_needs_it() {
        let shared = shared();
        let ended = Cell::new(0);
        let receive = |report| receive(&shared, report, &|| ended.set(ended.get() + 1));
        for (report, reader) in [
            (Report::Disks, Role::Device),
            (Report::Volumes, Role::Device),
            (Report::PowerSource, Role::Device),
            (Report::Sessions, Role::Worker),
            (Report::Resumed, Role::Sampler),
        ] {
            shared.changes(reader);
            receive(report);
            assert!(shared.next_change(reader).is_some(), "{report:?}");
        }
        receive(Report::Dark(true));
        receive(Report::Locked(true));
        receive(Report::Dark(false));
        let locked = Screen {
            locked: true,
            dark: false,
        };
        assert_eq!(shared.screen(), locked);
        assert_eq!(ended.get(), 0);
        receive(Report::SessionEnds);
        assert_eq!(ended.get(), 1);
    }
}
