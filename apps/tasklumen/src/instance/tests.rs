use super::*;
use tasklumen_core::model::{Collector, CollectorCost, Mono, Sig, Why as Core};
use tasklumen_core::sim::{SimProbe, Story};

#[test]
fn a_page_comes_across_as_it_was_asked_for() {
    let pages = [
        wire::Page::Now,
        wire::Page::Processes,
        wire::Page::Performance(wire::PerfView::Cpu),
        wire::Page::Performance(wire::PerfView::Memory),
        wire::Page::Performance(wire::PerfView::Disk {
            number: 2,
            generation: 7,
        }),
        wire::Page::Performance(wire::PerfView::Nic(11)),
        wire::Page::Performance(wire::PerfView::Gpu(12)),
        wire::Page::AppHistory,
        wire::Page::Startup,
        wire::Page::Users,
        wire::Page::Details,
        wire::Page::Services,
        wire::Page::MemoryMap,
        wire::Page::Ports,
    ];
    for page in pages {
        assert_eq!(to_wire(from_wire(page)), Some(page));
    }
    // They need no readings, so nobody asks a running app for them.
    assert_eq!(to_wire(Page::LookBack), None);
    assert_eq!(to_wire(Page::Settings), None);
}

#[test]
fn a_status_says_what_is_missing_and_why() {
    let early = status(None, Surface::Visible);
    assert_eq!(early.version.as_str(), env!("CARGO_PKG_VERSION"));
    assert_eq!(early.processes, Input::Unavailable(Why::NotSampledYet));
    assert!(!early.proves_itself(None));

    let mut broken = Snapshot::empty(1, Mono(5), 0, Core::AccessDenied);
    let cost = |collector, device, stretched, state| CollectorCost {
        collector,
        device,
        cost_ms: Sig::Value(1.),
        stretched,
        state,
        error: None,
    };
    broken.self_cost.collectors = vec![
        cost(Collector::Disks, Some(0), 2, CollectorState::Working),
        cost(Collector::Disks, Some(1), 4, CollectorState::Working),
        cost(Collector::Gpu, None, 1, CollectorState::Stuck),
        cost(Collector::Cpu, None, 1, CollectorState::Working),
    ];
    let broken = status(Some(&broken), Surface::Minimized);
    assert_eq!(broken.cpu, Input::Unavailable(Why::AccessDenied));
    assert_eq!(broken.surface, Surface::Minimized);
    let stretched: Vec<_> = broken
        .stretched
        .iter()
        .map(|it| (it.collector.as_str(), it.times))
        .collect();
    assert_eq!(stretched, [("Disks", 4)]);
    let failed: Vec<_> = broken.failed.iter().map(Word::as_str).collect();
    assert_eq!(failed, ["Gpu"]);
}

#[test]
fn a_running_pc_proves_that_this_version_works() {
    let probe = SimProbe::new(Story::Calm, 7, 1_766_000_000);
    for ms in (0..=2000).step_by(250) {
        probe.pump(Mono(probe.begins().0 + ms));
    }
    let status = status(probe.latest().as_deref(), Surface::Visible);
    assert_eq!(
        (status.processes, status.cpu, status.memory),
        (Input::Value, Input::Value, Input::Value)
    );
    assert!(status.proves_itself(None));
}

#[test]
fn the_window_answers_before_it_shows_itself() {
    let (window, requests) = async_channel::unbounded::<Show>();
    let thread_of_the_window = thread::spawn(move || {
        let request = requests.recv_blocking().unwrap();
        assert_eq!(request.page, Some(Page::Processes));
        assert!(request.accept());
    });
    let page = wire::PageRef {
        page: wire::Page::Processes,
        sort: None,
        select: None,
    };
    let nonce = Nonce([3; 16]);
    assert_eq!(
        show(&window, Some(page), Some(nonce)),
        Some(AppReply::Shown)
    );
    thread_of_the_window.join().unwrap();
}

#[test]
fn a_window_that_does_not_answer_hangs() {
    let (window, requests) = async_channel::unbounded::<Show>();
    assert_eq!(show(&window, None, None), None);
    // Too late: whoever asked has given up.
    let late = requests.try_recv().unwrap();
    assert!(!late.accept());
    // Without a window nobody answers either.
    drop(requests);
    assert_eq!(show(&window, None, None), None);
}
