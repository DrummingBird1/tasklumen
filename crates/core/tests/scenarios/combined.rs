//! Several things at once: what is the cause, what only follows from it, and what comes first.

use super::{
    pc::{Disk, GB, MB, Pc, Periods},
    story::Story,
};
use tasklumen_core::{
    model::{Mono, SignalId, SignalSet, Title},
    rules::{ArgName, Evidence, RuleId, VerdictState},
};

const BROWSER: &str = "Northwind Browser";
const IN_FRONT: &str = "Quillbrook Writer";
const VIDEO: &str = "Lanternfish Video";
const WORKER: &str = "Saltmarsh Backup";

fn with_hard_disk() -> Pc {
    let mut pc = Pc::laptop();
    pc.disks = vec![Disk::hard_disk('C')];
    pc
}

/// What another rule found stands below the sentence, and nowhere else.
fn explains(story: &Story, signal: SignalId) {
    let headline = story.last().headline.as_ref().unwrap();
    let is_about =
        |line: &Evidence| matches!(line, Evidence::Limit { signal: it, .. } if *it == signal);
    assert!(
        headline.evidence.iter().any(is_about),
        "{:?}",
        headline.evidence
    );
    assert_eq!(story.also(), "");
}

#[test]
fn an_update_explains_a_busy_disk() {
    let mut pc = with_hard_disk();
    pc.report(SignalId::EvUpdate, 43, 7, 60);
    pc.disks[0].is_busy(60.);
    let host = pc.part("Windows Update", "svchost.exe", Title::Name("".into()));
    (host.io, host.disk) = (20e6, 20e6);
    let story = Story::of("An update keeps a hard disk busy", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 update-installing-disk early, 15 update-installing-disk"
    );
    explains(&story, SignalId::DiskLatency);
}

#[test]
fn a_scan_explains_a_busy_processor() {
    let mut pc = Pc::laptop();
    pc.report(SignalId::EvDefender, 1000, 9, 60);
    pc.works("Windows Security", 0.95);
    let story = Story::of("A scan takes the whole processor", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-scan early, 15 av-scan"
    );
    explains(&story, SignalId::CpuTotal);
}

/// 8 GB and hardly anything left, so Windows moves memory to the disk and back all the time.
fn out_of_memory() -> Pc {
    let mut pc = Pc::laptop();
    pc.free = 240 * MB;
    // At 40 ms each, the pages take 35% of the time of the disk.
    (pc.pages, pc.page_reads) = (8.75, 8.75);
    let disk = &mut pc.disks[0];
    (disk.active, disk.latency) = (0.98, 40.);
    (disk.reads, disk.writes) = (12.5, 12.);
    pc.app(BROWSER).private = 3100 * MB;
    pc.app(IN_FRONT).private = 900 * MB;
    pc.front = Some(BROWSER);
    pc
}

#[test]
fn little_memory_explains_a_busy_disk() {
    let story = Story::of(
        "Little memory, and the disk stands in for it",
        out_of_memory(),
        60,
    );
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 mem-low-named early, 14 mem-low-named"
    );
    explains(&story, SignalId::DiskLatency);
    let headline = story.last().headline.as_ref().unwrap();
    assert_eq!(format!("{:.1}", headline.score), "97.2");
    assert_eq!(story.button(), "Ask Northwind Browser to close");
}

#[test]
fn an_app_that_grows_explains_little_memory() {
    let pc = Pc::laptop().with(Periods::TRAY);
    let mut story = Story::new("An app grows until no memory is left", pc);
    for minute in 0..=100_u64 {
        let pc = &mut story.pc;
        let app = pc.app(WORKER);
        app.commit = (900 + 30 * minute) * MB;
        app.private = app.commit;
        pc.free = (3400 - 29 * minute) * MB;
        (pc.pages, pc.page_reads) = if minute > 85 { (900., 400.) } else { (20., 2.) };
        pc.disks[0].latency = if minute > 85 { 4. } else { 0.4 };
        story.until((minute + 1) * 60);
    }
    let told = story.told();
    assert!(told.contains("4200 mem-growing-minutes, "), "{told}");
    assert_eq!(story.last().variant().name(), "mem-low-growing", "{told}");
    assert_eq!(
        story.sentence(),
        "Your PC is low on memory. Saltmarsh Backup has grown from 900 MB to 3.8 GB."
    );
    assert_eq!(story.also(), "");
}

#[test]
fn one_app_that_takes_most_says_more_than_the_start() {
    let mut pc = Pc::laptop();
    pc.signin = Mono(Pc::BEGINS.0 - 90_000);
    for name in ["Alder", "Birch", "Cedar"] {
        pc.app(name).cpu = 0.1;
    }
    pc.works(WORKER, 0.95);
    let story = Story::of("Four apps start, and one of them takes 60%", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
    assert_eq!(story.also(), "startup-busy");
}

#[test]
fn an_update_goes_on_after_the_start() {
    let mut pc = Pc::laptop();
    pc.signin = Mono(Pc::BEGINS.0 - 90_000);
    for name in ["Alder", "Birch", "Cedar"] {
        pc.app(name).cpu = 0.1;
    }
    pc.update_worker().cpu = 0.6;
    let story = Story::of("Three apps start while an update is finished", pc, 60);
    assert_eq!(story.last().variant().name(), "update-maintenance");
    assert_eq!(story.also(), "");
}

#[test]
fn an_app_may_only_wait_for_the_disk() {
    let mut pc = with_hard_disk();
    pc.disks[0].is_busy(60.);
    pc.hangs(BROWSER);
    let story = Story::of("A busy disk, and an app in the background hangs", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy early, 15 disk-busy"
    );
    assert_eq!(story.also(), "hung-named");
}

#[test]
fn the_app_in_front_matters_more_if_the_disk_is_only_a_little_slow() {
    let mut pc = Pc::laptop();
    pc.disks[0].is_busy(20.);
    let mut story = Story::of("The app in front hangs at second 30", pc.clone(), 30);
    story.pc.hangs(IN_FRONT);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy early, 15 disk-busy, 40 hung-named"
    );
    assert_eq!(story.also(), "disk-busy");

    pc.disks[0].is_busy(40.);
    let mut story = Story::of("The same with a disk that needs twice as long", pc, 30);
    story.pc.hangs(IN_FRONT);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy early, 15 disk-busy"
    );
    assert_eq!(story.also(), "hung-named");
}

#[test]
fn a_name_needs_a_fresh_proof() {
    let hidden = |title, periods| {
        let mut pc = Pc::desktop().with(periods);
        pc.gpus[0].load = 1.;
        pc.app(VIDEO).gpu = 0.95;
        Story::of(title, pc, 600)
    };
    let story = hidden("A hidden app, and Tasklumen is only an icon", Periods::TRAY);
    let told = story.told();
    let names: Vec<_> = told.split(", ").collect();
    let [.., named, generic] = names[..] else {
        panic!("{told}");
    };
    let second = |text: &str| text.split_once(' ').unwrap().0.parse::<u64>().unwrap();
    assert!(named.ends_with(" gpu-busy"), "{told}");
    assert!(generic.ends_with(" gpu-busy-generic"), "{told}");
    // For a minute the rule may ask for more, and the last answer counts for 25 seconds.
    assert!(second(generic) - second(named) <= 60 + 25 + 1, "{told}");
    assert_eq!(story.last().state, VerdictState::Finding);

    let story = hidden("The same while a page of Tasklumen is open", Periods::PAGE);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 gpu-busy early, 21 gpu-busy"
    );
}

#[test]
fn traffic_inside_the_pc_proves_nothing() {
    let mut pc = Pc::laptop();
    pc.net.rx = 0.85 * 400e6 / 8.;
    pc.app(WORKER).net = 1e9;
    let story = Story::of("An app talks to itself with 1 GB a second", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 net-full early, 23 net-full"
    );
}

#[test]
fn apps_that_use_more_than_there_is_are_not_believed() {
    let mut pc = Pc::laptop();
    pc.app(WORKER).cpu = 0.8;
    pc.app(VIDEO).cpu = 0.3;
    pc.cpu = Some(0.9);
    let story = Story::of("The apps use 113%, and the processor 90%", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-busy early, 15 cpu-busy"
    );
}

#[test]
fn growth_goes_on_after_a_sleep() {
    let pc = Pc::laptop().with(Periods::TRAY);
    let mut story = Story::new("40 minutes, three hours of sleep, and 40 minutes", pc);
    let grow = |story: &mut Story, minutes: u64, begins: u64| {
        for minute in 1..=minutes {
            story.pc.app(WORKER).commit += 30 * MB;
            story.until(begins + minute * 60);
        }
    };
    grow(&mut story, 40, 0);
    story.sleeps(3 * 3600);
    grow(&mut story, 25, 2400 + 3 * 3600);
    assert!(!story.told().contains("growing"), "{}", story.told());
    grow(&mut story, 10, 3900 + 3 * 3600);
    assert_eq!(story.last().variant().name(), "mem-growing-minutes");
}

#[test]
fn the_clock_on_the_wall_changes_nothing() {
    let mut pc = Pc::laptop();
    pc.signin = Mono(Pc::BEGINS.0 - 240_000);
    pc.report(SignalId::EvUpdate, 43, 7, 60);
    pc.update_worker().cpu = 0.4;
    for name in ["Alder", "Birch", "Cedar"] {
        pc.app(name).cpu = 0.12;
    }
    let mut story = Story::of("The clock goes back by an hour at second 60", pc, 60);
    let before = story.told();
    story.pc.clock_s = -3600;
    story.until(200);
    assert_eq!(story.told(), before);
    assert_eq!(
        before,
        "0 verdict-checking, 3 update-installing early, 15 update-installing"
    );
}

/// On battery everything is read less often. A name must not come and go because of that.
#[test]
fn saving_power_costs_no_name() {
    let mut pc = Pc::laptop().with(Periods::SAVER);
    pc.works(WORKER, 0.9);
    let story = Story::of("A busy processor, and Windows saves power", pc, 300);
    let told = story.told();
    let named = told.find("cpu-named").expect(&told);
    assert!(!told[named..].contains("cpu-busy"), "{told}");
    assert_eq!(story.last().variant().name(), "cpu-named", "{told}");
}

#[test]
fn nothing_hurries_for_a_note() {
    let mut pc = Pc::laptop().with(Periods::TRAY);
    (pc.disks[0].free, pc.disks[0].total) = (4 * GB, 256 * GB);
    pc.restart_pending = true;
    let mut story = Story::new("Half an hour with two notes", pc);
    for minute in 1..=30 {
        story.until(minute * 60);
        assert_eq!(story.engine.needs(), SignalSet::EMPTY);
    }
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "space-low, update-restart");
}

#[test]
fn several_services_in_one_process_have_one_name() {
    let mut pc = Pc::laptop().with_memory(3);
    let title = Title::SharedHost(3);
    pc.part("Several services", "svchost.exe", title).cpu = 0.9;
    for (service, host) in &mut pc.services {
        if matches!(*service, "wuauserv" | "UsoSvc") {
            *host = "Several services";
        }
    }
    pc.services.push(("Dnscache", "Several services"));
    let story = Story::of("Nobody knows which of the services it is", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
    assert_eq!(
        story.sentence(),
        "The processor is 94% busy. Windows services (3) is using 90%."
    );
    assert_eq!(story.button(), "Show Processes");
}

#[test]
fn a_finding_never_names_the_same_rule_twice() {
    // Two disks, two graphics cards and two apps that hang: each rule chooses one.
    let mut pc = Pc::desktop();
    pc.disks[0].is_busy(30.);
    pc.disks[1].is_busy(90.);
    pc.app(IN_FRONT).drive = 'D';
    pc.gpus.push(pc.gpus[0]);
    (pc.gpus[0].load, pc.gpus[1].load) = (0.97, 1.);
    pc.hangs(BROWSER);
    pc.hangs(WORKER);
    pc.app(WORKER).cpu = 0.01;
    let story = Story::of("Everything twice", pc, 60);
    let last = story.last();
    let rules: Vec<_> = last.also.iter().map(|it| it.rule).collect();
    assert_eq!(rules, [RuleId::R12, RuleId::R08]);
    let headline = last.headline.as_ref().unwrap();
    assert_eq!(headline.rule, RuleId::R03);
    assert!(headline.args.get(ArgName::App).is_none());
}
