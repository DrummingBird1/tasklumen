use super::*;
use crate::model::{Column, ColumnSet, GpuId};

const T: Mono = Mono(100_000);

fn later(seconds: f32) -> Mono {
    T.plus(Duration::from_secs_f32(seconds))
}

fn secs(seconds: f32) -> Pace {
    Pace::Every(Duration::from_secs_f32(seconds))
}

fn window(page: Page) -> (Consumer, Demand) {
    let demand = Demand {
        surface: Surface::Visible,
        page,
        ..Demand::none()
    };
    (Consumer::Window, demand)
}

fn needs(demands: &[(Consumer, Demand)]) -> Needs<'_> {
    Needs {
        demands,
        speed: Speed::Normal,
        battery_saver: false,
        pending: SignalSet::EMPTY,
        shown: SignalSet::EMPTY,
    }
}

fn planned(needs: &Needs<'_>) -> Timetable {
    let mut table = Timetable::idle(T);
    table.plan(T, needs);
    table
}

#[test]
fn every_row_has_its_own_place() {
    for (place, row) in Row::ALL.iter().enumerate() {
        assert_eq!(*row as usize, place);
    }
}

/// Rules are there all the time, so what they need has to run without any window too.
#[test]
fn in_the_tray_every_signal_of_a_rule_is_read() {
    use crate::{model::UsedBy, rules::RuleId};
    let tray = planned(&needs(&[]));
    for id in SignalId::ALL {
        let ruled = id
            .used_by()
            .iter()
            .any(|user| matches!(user, UsedBy::Rule(_) | UsedBy::Calm));
        let names_only = matches!(id, SignalId::ProcGpu | SignalId::ProcNet);
        if ruled && !names_only {
            assert_ne!(tray.pace(id.row()), Pace::Idle, "{id}");
        }
    }
    // The two exceptions run when their rule asks for them.
    for (rule, row) in [(RuleId::R08, Row::GpuProcess), (RuleId::R11, Row::Service)] {
        let names = row.names_from();
        assert!(crate::rules::needs(rule).overlaps(names));
        let asked = Needs {
            pending: names,
            ..needs(&[])
        };
        assert!(planned(&asked).period(row).is_some(), "{rule}");
    }
}

#[test]
fn the_shortest_period_wins() {
    let both = [
        window(Page::Now),
        window(Page::Performance(PerfView::Gpu(GpuId(1)))),
    ];
    assert_eq!(planned(&needs(&both[..1])).pace(Row::Gpu), secs(2.));
    assert_eq!(
        planned(&needs(&both[..1])).pace(Row::GpuSensors),
        Pace::Idle
    );
    let merged = planned(&needs(&both));
    assert_eq!(merged.pace(Row::Gpu), secs(1.));
    assert_eq!(merged.pace(Row::GpuSensors), secs(2.));
    assert_eq!(merged.pace(Row::Sweep), secs(1.));
}

#[test]
fn a_column_switches_on_only_what_it_shows() {
    let mut processes = window(Page::Details);
    let table = planned(&needs(&[processes.clone()]));
    assert_eq!(table.pace(Row::GpuProcess), Pace::Idle);
    assert_eq!(table.pace(Row::Columns), Pace::Idle);
    processes.1.columns = ColumnSet::of(&[Column::Cpu, Column::Gpu, Column::CommandLine]);
    let table = planned(&needs(&[processes]));
    assert_eq!(table.pace(Row::GpuProcess), secs(2.));
    assert_eq!(table.pace(Row::Columns), secs(5.));
    assert_eq!(table.pace(Row::GpuProcessMemory), Pace::Idle);
    assert_eq!(table.pace(Row::Service), Pace::Idle);
}

/// Without the command line, all rows of a browser would have the same name.
#[test]
fn the_process_page_always_reads_what_its_rows_are_for() {
    let table = planned(&needs(&[window(Page::Processes)]));
    assert_eq!(table.pace(Row::Columns), secs(5.));
}

#[test]
fn a_minimised_window_costs_no_more_than_the_tray() {
    let mut demand = window(Page::Processes);
    demand.1.surface = Surface::Minimized;
    let minimised = [demand];
    for saver in [false, true] {
        let with = Needs {
            battery_saver: saver,
            ..needs(&minimised)
        };
        let without = Needs {
            demands: &[],
            ..with
        };
        assert_eq!(planned(&with), planned(&without));
    }
}

#[test]
fn a_quick_rule_gets_what_it_waits_for() {
    let pending = |ids: &[SignalId]| {
        planned(&Needs {
            pending: SignalSet::of(ids),
            ..needs(&[])
        })
    };
    let disk = pending(&[SignalId::ProcIo, SignalId::ProcDisk]);
    assert_eq!(disk.pace(Row::Sweep), secs(2.));
    assert_eq!(disk.pace(Row::Service), secs(2.));
    assert_eq!(disk.pace(Row::GpuProcess), Pace::Idle);
    let gpu = pending(&[SignalId::ProcGpu]);
    assert_eq!(gpu.pace(Row::GpuProcess), secs(10.));
    assert_eq!(gpu.pace(Row::Service), Pace::Idle);
    // The network rule never makes the sweep faster.
    let net = pending(&[SignalId::ProcNet]);
    assert_eq!(net.pace(Row::Service), secs(2.));
    assert_eq!(net.pace(Row::Sweep), secs(5.));
}

#[test]
fn the_battery_saver_slows_the_tray_but_not_the_page() {
    let saver = Needs {
        battery_saver: true,
        pending: SignalSet::of(&[SignalId::ProcCpu, SignalId::ProcGpu]),
        ..needs(&[])
    };
    let tray = planned(&saver);
    assert_eq!(tray.pace(Row::Sweep), secs(10.));
    assert_eq!(tray.pace(Row::Gpu), Pace::Paused);
    assert_eq!(tray.pace(Row::GpuProcess), Pace::Paused);
    assert_eq!(tray.outdated(Row::Gpu, Some(T), T), Some(Why::Paused));
    let demands = [window(Page::Now)];
    let open = planned(&Needs {
        demands: &demands,
        ..saver
    });
    assert_eq!(open.pace(Row::Sweep), secs(1.));
    assert_eq!(open.pace(Row::Gpu), secs(2.));
    assert_eq!(open.pace(Row::GpuProcess), secs(10.));
}

#[test]
fn a_name_on_the_screen_stays_there() {
    let demands = [window(Page::Now)];
    let shown = Needs {
        shown: SignalSet::of(&[SignalId::ProcGpu]),
        ..needs(&demands)
    };
    assert_eq!(planned(&shown).pace(Row::GpuProcess), secs(10.));
    // Nobody sees it in the tray.
    let hidden = Needs {
        demands: &[],
        ..shown
    };
    assert_eq!(planned(&hidden).pace(Row::GpuProcess), Pace::Idle);
}

#[test]
fn the_speed_of_the_user_changes_only_the_window() {
    let demands = [window(Page::Processes)];
    let at = |speed| {
        planned(&Needs {
            speed,
            ..needs(&demands)
        })
    };
    let high = at(Speed::High);
    assert_eq!(high.pace(Row::Sweep), secs(0.5));
    assert_eq!(high.pace(Row::Fast), secs(0.5));
    assert_eq!(high.pace(Row::Windows), secs(2.));
    // The rules still get the processor every second.
    let low = at(Speed::Low);
    assert_eq!(low.pace(Row::Fast), secs(1.));
    assert_eq!(low.pace(Row::Sweep), secs(4.));
    let paused = at(Speed::Paused);
    assert_eq!(paused, planned(&needs(&[])));
}

#[test]
fn the_widget_and_the_command_line_ask_for_single_signals() {
    let wants = |consumer, surface, ids: &[SignalId]| {
        let demand = Demand {
            surface,
            signals: SignalSet::of(ids),
            ..Demand::none()
        };
        planned(&needs(&[(consumer, demand)]))
    };
    let ids = [SignalId::NicRx, SignalId::GpuTemp];
    let widget = wants(Consumer::Widget, Surface::Visible, &ids);
    assert_eq!(widget.pace(Row::Net), secs(2.));
    assert_eq!(widget.pace(Row::GpuSensors), secs(2.));
    assert_eq!(widget.pace(Row::Sweep), secs(5.));
    let hidden = wants(Consumer::Widget, Surface::Hidden, &ids);
    assert_eq!(hidden, planned(&needs(&[])));
    let cli = wants(Consumer::Cli, Surface::Hidden, &ids);
    assert_eq!(cli.pace(Row::Net), secs(1.));
}

#[test]
fn a_reading_is_out_of_date_after_three_periods() {
    let mut table = Timetable::idle(T);
    table.set(T, Row::Fast, secs(1.));
    let read = Some(later(2.));
    assert_eq!(table.outdated(Row::Fast, read, later(5.)), None);
    assert_eq!(
        table.outdated(Row::Fast, read, later(5.1)),
        Some(Why::SourceFailed)
    );
    // Nothing has come yet, then nothing came at all.
    assert_eq!(
        table.outdated(Row::Fast, None, later(1.)),
        Some(Why::NotSampledYet)
    );
    assert_eq!(
        table.outdated(Row::Fast, None, later(3.1)),
        Some(Why::SourceFailed)
    );
    // It was not read again because nothing changed.
    assert_eq!(table.outdated(Row::Push, Some(T), later(1e6)), None);
    assert_eq!(
        table.outdated(Row::Push, None, later(1e6)),
        Some(Why::NotSampledYet)
    );
}

#[test]
fn a_shorter_period_gives_the_source_time_to_follow() {
    let mut table = Timetable::idle(T);
    table.set(T, Row::Net, secs(10.));
    table.set(later(20.), Row::Net, secs(1.));
    let read = Some(later(11.));
    assert_eq!(table.outdated(Row::Net, read, later(23.)), None);
    assert_eq!(
        table.outdated(Row::Net, read, later(23.1)),
        Some(Why::SourceFailed)
    );
}

#[test]
fn a_page_keeps_its_last_value_for_a_moment() {
    let mut table = Timetable::idle(T);
    table.set(T, Row::PagePdh, secs(1.));
    let read = Some(later(1.));
    table.set(later(1.), Row::PagePdh, Pace::Idle);
    assert_eq!(table.outdated(Row::PagePdh, read, later(11.)), None);
    assert_eq!(
        table.outdated(Row::PagePdh, read, later(12.)),
        Some(Why::NotSampledYet)
    );
    // Back after a moment: the old value bridges the gap until the next one.
    let mut quick = table.clone();
    quick.set(later(6.), Row::PagePdh, secs(1.));
    assert_eq!(quick.outdated(Row::PagePdh, read, later(7.)), None);
    // Back after a long time: nothing old appears.
    let mut slow = table.clone();
    slow.set(later(20.), Row::PagePdh, Pace::Paused);
    slow.set(later(25.), Row::PagePdh, secs(1.));
    assert_eq!(
        slow.outdated(Row::PagePdh, read, later(25.)),
        Some(Why::NotSampledYet)
    );
    assert_eq!(
        slow.outdated(Row::PagePdh, Some(later(26.)), later(27.)),
        None
    );
}

#[test]
fn after_sleep_nothing_old_is_shown_and_nothing_counts_as_failed() {
    let mut table = planned(&needs(&[]));
    let read = Some(later(1.));
    table.slept(later(9000.));
    assert_eq!(
        table.outdated(Row::Fast, read, later(9000.)),
        Some(Why::NotSampledYet)
    );
    // The network route did not change only because the PC slept.
    assert_eq!(table.outdated(Row::Push, read, later(9000.)), None);
}

#[test]
fn a_stretched_row_is_not_out_of_date_too_early() {
    let mut table = Timetable::idle(T);
    table.set(T, Row::Gpu, secs(1.));
    table.set(T, Row::Sweep, secs(5.));
    table.stretch(T, Row::Gpu, 4);
    table.stretch(T, Row::Sweep, 4);
    assert_eq!(table.pace(Row::Gpu), secs(4.));
    assert_eq!(table.outdated(Row::Gpu, Some(T), later(12.)), None);
    // The process list has a limit, unless the battery saver set a slower pace anyway.
    assert_eq!(table.pace(Row::Sweep), secs(10.));
    table.stretch(T, Row::Gpu, 0);
    assert_eq!(table.pace(Row::Gpu), secs(1.));
}

#[test]
fn a_name_needs_a_recent_reading_at_every_pace() {
    let s = Duration::from_secs;
    assert!(fresh_enough_to_name(s(10), s(1)));
    assert!(!fresh_enough_to_name(s(11), s(1)));
    assert!(fresh_enough_to_name(s(25), s(10)));
    assert!(!fresh_enough_to_name(s(26), s(10)));
}
