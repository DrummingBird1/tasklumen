//! What stands below the sentence: the reason, and the first line on the page of a device.

use super::{
    english,
    pc::{Disk, GB, MB, Pc},
    story::Story,
};
use tasklumen_core::{
    model::{Column, LinkSpeed, Media, PerfView, PowerMode, Sig, SignalId, Title, Why},
    rules::{Bar, BarName, HeadId, Picture, ReasonId, Standing, Verdict},
};

const BROWSER: &str = "Northwind Browser";
const IN_FRONT: &str = "Quillbrook Writer";
const VIDEO: &str = "Lanternfish Video";
const WORKER: &str = "Saltmarsh Backup";

fn reason(verdict: &Verdict) -> Option<ReasonId> {
    verdict.proof.as_ref().map(|proof| proof.reason)
}

/// Each change of the reason with its second, such as "3 why-cpu-most".
fn reasons(story: &Story) -> String {
    let mut told: Vec<(f64, Option<ReasonId>)> = Vec::new();
    for (at, verdict) in &story.said {
        let reason = reason(verdict);
        if told.last().is_none_or(|(_, last)| *last != reason) {
            told.push((*at as f64 / 1000., reason));
        }
    }
    let told = told.iter().map(|(at, reason)| match reason {
        Some(reason) => format!("{at} {reason}"),
        None => format!("{at} -"),
    });
    told.collect::<Vec<_>>().join(", ")
}

/// The same for the first line of a device.
fn heads(story: &Story, is_it: impl Fn(&PerfView) -> bool) -> String {
    let mut told: Vec<(f64, HeadId)> = Vec::new();
    for (at, verdict) in &story.said {
        let mut devices = verdict.devices.iter();
        let Some(device) = devices.find(|device| is_it(&device.view)) else {
            continue;
        };
        if told.last().is_none_or(|(_, last)| *last != device.head) {
            told.push((*at as f64 / 1000., device.head));
        }
    }
    let told = told.iter().map(|(at, head)| format!("{at} {head}"));
    told.collect::<Vec<_>>().join(", ")
}

#[track_caller]
fn is_because(title: &str, pc: Pc, expected: ReasonId) -> Story {
    let story = Story::of(title, pc, 60);
    assert_eq!(reason(story.last()), Some(expected), "{title}");
    story
}

fn working(load: f64) -> Pc {
    let mut pc = Pc::laptop();
    pc.works(WORKER, load);
    pc
}

fn bars(story: &Story) -> (Column, &[Bar]) {
    match &story.last().proof.as_ref().unwrap().picture {
        Picture::Apps { by, bars, .. } => (*by, bars),
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_says_when_it_gets_better() {
    let mut story = Story::new("94%, then 80% from second 40 to 70", working(0.94));
    story.until(40).pc.works(WORKER, 0.8);
    story.until(70).pc.works(WORKER, 0.94);
    story.until(100).pc.works(WORKER, 0.01);
    story.until(130);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named, 107 cpu-named ended, \
         112 verdict-calm"
    );
    let told = reasons(&story);
    assert!(
        told.starts_with("0 -, 3 why-cpu-most, 4") && told.contains(" why-easing, 7"),
        "{told}"
    );
    // The numbers are those of the moment again.
    assert_eq!(
        english::sentence(story.at(65)),
        "The processor is 80% busy. Saltmarsh Backup is using 76%."
    );
}

#[test]
fn less_work_does_not_cool_a_processor() {
    const HEAT: u32 = 1;
    let mut pc = working(0.75);
    pc.limit = (0.6, HEAT);
    let mut story = Story::new("A hot processor with less to do from second 60 on", pc);
    story.until(60).pc.works(WORKER, 0.45);
    story.until(120);
    assert_eq!(
        reasons(&story),
        "0 -, 6 why-throttle-heat",
        "only the limit of the speed counts"
    );
    let cpu = |view: &PerfView| *view == PerfView::Cpu;
    assert!(
        heads(&story, cpu).ends_with("head-processor-slowed"),
        "{}",
        heads(&story, cpu)
    );
    story.pc.limit = (0.85, HEAT);
    story.until(150);
    assert_eq!(reason(story.last()), Some(ReasonId::Easing));
}

#[test]
fn a_disk_that_answers_again_is_not_silent_at_once_again() {
    let mut story = Story::new("The disk stops, and finishes one request", Pc::laptop());
    story.until(2);
    let mut waits = 0.;
    for second in 3..=100 {
        waits += 1000.;
        let disk = &mut story.pc.disks[0];
        disk.is_busy(waits);
        (disk.reads, disk.writes, disk.bytes) = (0., 0., Some(0.));
        if second == 60 {
            (disk.reads, waits) = (1., 1000.);
        }
        story.until(second);
    }
    assert_eq!(
        story.told(),
        "0 verdict-checking, 17 disk-busy, 25 disk-silent, 60 disk-slow, 90 disk-silent"
    );
    let disk = |view: &PerfView| matches!(view, PerfView::Disk(_));
    let told = heads(&story, disk);
    assert!(told.contains("head-disk-silent"), "{told}");
    let line = english::reason(story.last()).unwrap();
    assert!(line.contains("for 40 seconds"), "{line}");
}

#[test]
fn a_slow_disk_has_a_letter_or_none() {
    let slow = |letter| {
        let mut pc = Pc::laptop();
        let disk = &mut pc.disks[0];
        disk.letter = letter;
        (disk.active, disk.latency, disk.bytes) = (0.6, 110., Some(5. * MB as f64));
        (disk.reads, disk.writes) = (10., 10.);
        pc
    };
    let story = is_because("Disk C is slow", slow(Some('C')), ReasonId::DiskSlow);
    let line = english::reason(story.last()).unwrap();
    assert!(
        line.starts_with("On disk C:, less than 10 ms is normal."),
        "{line}"
    );
    is_because(
        "A disk without a letter",
        slow(None),
        ReasonId::DiskSlowPlain,
    );
}

#[test]
fn why_the_pc_holds_the_processor_back_depends_on_its_power() {
    const POWER: u32 = 2;
    let held = || {
        let mut pc = working(0.75);
        pc.limit = (0.5, POWER);
        pc
    };
    is_because("Plugged in", held(), ReasonId::ThrottlePower);
    let mut pc = held();
    pc.power.on_ac = false;
    is_because("On battery", pc, ReasonId::ThrottlePowerBattery);
    let mut pc = held();
    pc.power.battery = None;
    is_because("Without a battery", pc, ReasonId::ThrottlePowerDesktop);

    let mut pc = working(0.6);
    (pc.mode, pc.limit) = (PowerMode::Saver, (0.55, 0));
    is_because("Battery saver", pc.clone(), ReasonId::ThrottleSaver);
    pc.power.battery = Some(Sig::Unavailable(Why::SourceFailed));
    is_because("The level is not known", pc, ReasonId::ThrottleSaverOn);
}

#[test]
fn a_long_update_is_longer_than_usual() {
    let mut pc = Pc::laptop();
    pc.report(SignalId::EvUpdate, 43, 7, 120);
    pc.update_worker().cpu = 0.35;
    let mut story = Story::of("An update for more than two hours", pc, 60);
    let (by, shown) = bars(&story);
    assert_eq!(by, Column::Cpu);
    assert!(shown[0].lit && shown[0].name == BarName::WindowsUpdate);
    assert!(shown[0].groups.len() > 1, "{:?}", shown[0]);
    story.until(7300);
    assert_eq!(
        reasons(&story).split(", ").last(),
        Some("7200 why-update-long"),
        "{}",
        reasons(&story)
    );
}

#[test]
fn a_service_cannot_be_closed() {
    use super::pc::Periods;
    let mut pc = Pc::laptop().with(Periods::TRAY);
    pc.part("Print", "print.exe", Title::ServiceHost("Print".into()));
    let mut story = Story::new("A service takes 400 MB more every ten minutes", pc);
    for minute in 1..=90 {
        story.until(minute * 60);
        let title = Title::ServiceHost("Print".into());
        story.pc.part("Print", "print.exe", title).commit = (900 + 40 * minute) * MB;
    }
    assert_eq!(reason(story.last()), Some(ReasonId::MemGrowingService));
}

#[test]
fn two_graphics_cards() {
    let mut pc = Pc::desktop();
    pc.gpus[0].load = 0.99;
    pc.app(VIDEO).gpu = 0.95;
    let one = is_because("One card", pc.clone(), ReasonId::GpuBusy);
    let (by, shown) = bars(&one);
    assert_eq!((by, shown[0].lit), (Column::Gpu, true));
    let mut other = pc.gpus[0];
    (other.load, other.memory) = (0.02, None);
    pc.gpus.push(other);
    let mut story = is_because("Two cards", pc, ReasonId::GpuBusyOne);

    // Then nobody makes half of the work.
    for name in [VIDEO, BROWSER, "Alder"] {
        story.pc.app(name).gpu = 0.33;
    }
    story.until(90);
    assert_eq!(reason(story.last()), Some(ReasonId::GpuShared));
}

#[test]
fn full_graphics_memory_is_shown_as_a_part_of_a_whole() {
    let mut pc = Pc::desktop();
    pc.gpus[0].memory = Some((7900 * MB, 8 * GB));
    let story = is_because("Graphics memory", pc, ReasonId::GpuMemory);
    let picture = &story.last().proof.as_ref().unwrap().picture;
    assert!(matches!(picture, Picture::Full { .. }), "{picture:?}");
    let card = |view: &PerfView| matches!(view, PerfView::Gpu(_));
    assert!(heads(&story, card).ends_with("head-graphics-memory"));
}

#[test]
fn a_full_drive_that_only_has_the_page_file() {
    let mut pc = Pc::desktop();
    pc.disks[0].free = 900 * MB;
    is_because("Windows is on it", pc, ReasonId::Space);
    let mut pc = Pc::desktop();
    (pc.disks[1].free, pc.disks[1].pagefile) = (900 * MB, true);
    is_because("Only the page file is on it", pc, ReasonId::SpaceMemory);
}

#[test]
fn only_the_service_knows_who_uses_the_network() {
    let mut pc = Pc::laptop();
    pc.net.link = LinkSpeed {
        rx: 100_000_000,
        tx: 100_000_000,
    };
    pc.net.rx = 0.9 * 100e6 / 8.;
    pc.app(BROWSER).net = 0.95 * pc.net.rx;
    let story = is_because("With the service", pc.clone(), ReasonId::NetFull);
    assert_eq!(bars(&story).0, Column::Network);
    let nic = |view: &PerfView| matches!(view, PerfView::Nic(_));
    assert!(heads(&story, nic).ends_with("head-network-full"));
    let story = is_because("Without it", pc.without_service(), ReasonId::NetFullService);
    let line = english::reason(story.last()).unwrap();
    assert!(
        line.starts_with("The connection carries 90 Mbit/s of 100 Mbit/s right now."),
        "{line}"
    );
}

#[test]
fn a_window_that_never_answers_again() {
    let mut pc = Pc::laptop();
    pc.hangs(IN_FRONT);
    let mut story = Story::of("A window hangs for hours", pc, 7300);
    let told = reasons(&story);
    let order = ["why-hung-seconds", "why-hung-minutes", "why-hung-hours"];
    let places = order.map(|name| told.find(name));
    assert!(
        places.iter().all(Option::is_some) && places.is_sorted(),
        "{told}"
    );
    story.pc.hangs(BROWSER);
    story.until(7400);
    assert_eq!(reason(story.last()), Some(ReasonId::HungMany));
}

#[test]
fn the_parts_of_low_memory_are_all_of_it() {
    let mut pc = Pc::laptop();
    pc.app(BROWSER).private = 3 * GB;
    pc.free = 240 * MB;
    (pc.pages, pc.page_reads) = (900., 400.);
    let story = is_because("Little memory", pc, ReasonId::MemPaging);
    let (by, shown) = bars(&story);
    assert_eq!(by, Column::Memory);
    assert!(shown[0].lit && shown.len() > 5, "{shown:?}");
    let memory = |view: &PerfView| *view == PerfView::Memory;
    assert!(heads(&story, memory).ends_with("head-memory-low"));

    let mut pc = Pc::laptop();
    pc.commit = (93 * GB / 10, 10 * GB);
    let story = is_because("Nearly all is promised", pc, ReasonId::MemCommit);
    assert_eq!(bars(&story).0, Column::Commit);
    assert!(heads(&story, memory).ends_with("head-memory-commit"));
}

#[test]
fn what_is_busy_when_nothing_stands_out() {
    let one = is_because("One app", working(0.7), ReasonId::UnsureCpuOne);
    assert_eq!(bars(&one).0, Column::Cpu);
    let mut pc = Pc::laptop();
    for name in ["Alder", "Birch", "Cedar", "Dogwood"] {
        pc.app(name).cpu = 0.17;
    }
    is_because("Four apps", pc, ReasonId::UnsureCpu);

    let mut pc = Pc::laptop();
    pc.disks = vec![Disk::hard_disk('C')];
    (pc.disks[0].active, pc.disks[0].latency) = (0.8, 20.);
    let story = is_because("The disk", pc, ReasonId::UnsureDisk);
    assert!(
        english::reason(story.last())
            .unwrap()
            .contains("busy 80% of the time, and each request took 20 ms")
    );

    let mut pc = Pc::laptop();
    pc.free = 1000 * MB;
    (pc.pages, pc.page_reads) = (900., 400.);
    let story = is_because("Memory", pc, ReasonId::UnsureMem);
    assert_eq!(bars(&story).0, Column::Memory);

    let mut story = Story::of("70% until second 40", working(0.7), 40);
    story.pc.works(WORKER, 0.1);
    story.until(60);
    assert!(
        reasons(&story).contains("why-unsure-over"),
        "{}",
        reasons(&story)
    );
}

/// The user says that the PC is slow, and no rule agrees.
#[test]
fn what_the_user_may_feel() {
    let asks = |title: &str, pc: Pc, expected| {
        let mut story = Story::of(title, pc, 60);
        let now = story.pc.now();
        story.engine.user_says_slow(now);
        story.until(80);
        assert_eq!(reason(story.last()), Some(expected), "{title}");
        story
    };
    asks("Nothing at all", Pc::laptop(), ReasonId::UnsureNormal);

    let mut pc = Pc::laptop();
    pc.limit = (0.6, 1);
    asks("A hot PC without work", pc, ReasonId::UnsureSpeed);

    let mut pc = Pc::laptop();
    pc.app(WORKER).cpu = 0.75;
    pc.app(WORKER).priority = 4;
    let story = asks("Work that gives way", pc, ReasonId::UnsureLow);
    let cpu = |view: &PerfView| *view == PerfView::Cpu;
    assert!(heads(&story, cpu).ends_with("head-processor-low"));

    let mut pc = Pc::laptop();
    pc.restart_pending = true;
    asks("Windows waits for a restart", pc, ReasonId::UnsureAlso);
}

#[test]
fn the_first_line_of_a_disk() {
    let disk = |view: &PerfView| matches!(view, PerfView::Disk(_));
    let mut pc = Pc::laptop();
    (pc.disks[0].active, pc.disks[0].latency, pc.disks[0].reads) = (0.99, 0.3, 9000.);
    let story = Story::of("A fast disk at 99%", pc, 60);
    assert!(
        heads(&story, disk).ends_with("head-disk-fast"),
        "{}",
        heads(&story, disk)
    );
    let device = &story.last().devices;
    let device = device.iter().find(|it| disk(&it.view)).unwrap();
    assert_eq!(device.standing, Some(Standing::Busy));

    let mut pc = Pc::laptop();
    pc.disks[0].media = Media::Ssd;
    let story = Story::of("A disk with little to do", pc, 60);
    assert!(
        heads(&story, disk).ends_with("head-disk-normal"),
        "{}",
        heads(&story, disk)
    );

    // Nobody judges it, so it has only its numbers.
    let mut pc = Pc::laptop();
    pc.disks.push(Disk {
        letter: None,
        fixed: false,
        windows: false,
        pagefile: false,
        ..Disk::ssd('E')
    });
    let story = Story::of("A second disk that nobody needs", pc, 30);
    let other = story.last().devices.iter().rfind(|it| disk(&it.view));
    let other = other.unwrap();
    assert_eq!((other.standing, other.head), (None, HeadId::Disk));
}
