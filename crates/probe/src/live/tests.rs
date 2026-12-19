use super::*;
use crate::{
    shared::tests::wait_for,
    win::{process_cycles, thread_cycles},
};
use std::{
    thread,
    time::{Duration, Instant},
};
use tasklumen_core::{
    history::MemStore,
    model::{Demand, Page},
    rules::Thresholds,
};

fn options() -> ProbeOptions {
    ProbeOptions {
        thresholds: Thresholds::default(),
        history: Box::new(MemStore::default()),
        speed: Speed::Normal,
        on_session_end: Box::new(|| {}),
        on_sleep: Box::new(|| {}),
    }
}

#[test]
fn it_reads_this_pc_until_it_is_dropped() {
    let probe = LiveProbe::start(options()).unwrap();
    let window = probe.subscribe(Consumer::Window);
    wait_for("wake-up", || window.try_recv().is_ok());
    wait_for("second snapshot", || {
        probe.latest().is_some_and(|snapshot| snapshot.seq >= 2)
    });
    let question = probe.request(Consumer::Window, Query::StartupItems);
    assert_eq!(probe.take(question), None);
    probe.settled(StartInfo::default());
    wait_for("answer", || {
        probe.take(question).is_some_and(|answer| answer.done)
    });

    let shared = Arc::downgrade(&probe.shared);
    drop(probe);
    wait_for("end of all threads", || shared.strong_count() == 0);
}

#[test]
fn another_window_does_not_end_the_wish_of_the_one_that_opens() {
    let probe = LiveProbe::with(options(), &[]).unwrap();
    probe.before_window_opens(Consumer::Window);
    let visible = Demand {
        surface: Surface::Visible,
        ..Demand::none()
    };
    let opening = || probe.shared.wishes().opening.is_some();
    probe.set_demand(Consumer::Widget, visible.clone());
    probe.set_demand(Consumer::Widget, Demand::none());
    assert!(opening());
    probe.set_demand(Consumer::Window, visible);
    assert!(!opening());
}

/// How many cycles one processor counts in a millisecond. The counter keeps its speed when the
/// processor changes its own.
fn cycles_per_ms() -> f64 {
    let spin = |_| {
        let (start, before) = (Instant::now(), thread_cycles());
        while start.elapsed() < Duration::from_millis(5) {}
        let cycles = thread_cycles() - before;
        cycles as f64 / (start.elapsed().as_secs_f64() * 1000.0)
    };
    // Every interruption makes it less.
    (0..50).map(spin).fold(0.0, f64::max)
}

/// Run it alone, because it counts the whole program:
/// `cargo test -p tasklumen-probe --profile quick -- --ignored --nocapture what_it_costs`.
#[test]
#[ignore = "it takes two minutes and only prints numbers"]
fn what_it_costs() {
    let per_ms = cycles_per_ms();
    let begin = Instant::now();
    let probe = LiveProbe::start(options()).unwrap();
    let started = begin.elapsed();
    let window = probe.subscribe(Consumer::Window);
    for number in [1, 2] {
        while probe.latest().is_none_or(|snapshot| snapshot.seq < number) {
            window.recv_blocking().unwrap();
        }
        println!("snapshot {number}: after {:.1?}", begin.elapsed());
    }
    println!("the start itself took {started:.1?}");
    probe.settled(StartInfo::default());
    let window = Demand {
        surface: Surface::Visible,
        page: Page::Processes,
        ..Demand::none()
    };
    for (what, demand) in [("in the tray", Demand::none()), ("with a window", window)] {
        probe.set_demand(Consumer::Window, demand);
        // What is read only once is over then.
        thread::sleep(Duration::from_secs(5));
        let snapshots = || probe.latest().map_or(0, |snapshot| snapshot.seq);
        let (start, cycles, first) = (Instant::now(), process_cycles(), snapshots());
        thread::sleep(Duration::from_secs(50));
        let seconds = start.elapsed().as_secs_f64();
        let ms = (process_cycles() - cycles) as f64 / per_ms / seconds;
        let snapshots = (snapshots() - first) as f64 / seconds;
        println!("{what}: {ms:.3} ms of one processor and {snapshots:.2} snapshots per second");
    }
}
