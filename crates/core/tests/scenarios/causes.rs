//! Memory, processor, disk and heat: each cause alone, and what is said about it.

use super::{
    pc::{Disk, GB, MB, Pc},
    story::Story,
};
use tasklumen_core::model::{Media, PowerMode, SignalId, Title, Why};

const BROWSER: &str = "Northwind Browser";
const IN_FRONT: &str = "Quillbrook Writer";
const WORKER: &str = "Saltmarsh Backup";

#[test]
fn many_tabs_fill_a_small_pc() {
    let mut pc = Pc::laptop();
    pc.app(BROWSER).private = 400 * MB;
    for _ in 0..30 {
        pc.helper(BROWSER).private = 90 * MB;
    }
    pc.free = 240 * MB;
    (pc.pages, pc.page_reads) = (900., 400.);
    let story = Story::of("Many tabs on a PC with 8 GB", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 mem-low-named early, 14 mem-low-named"
    );
    assert_eq!(
        story.sentence(),
        "Your PC is low on memory: 240 MB of 8 GB is free. Northwind Browser is using the most, \
         3.0 GB."
    );
    assert_eq!(story.button(), "Ask Northwind Browser to close");
}

#[test]
fn a_small_page_file_can_fill_up_while_memory_is_free() {
    let mut pc = Pc::laptop();
    pc.commit = (93 * GB / 10, 10 * GB);
    let story = Story::of("93% of all memory is promised to programs", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 mem-commit early, 14 mem-commit"
    );
    assert_eq!(story.button(), "Show MemoryMap");
}

#[test]
fn windows_reports_that_memory_ran_out() {
    let mut pc = Pc::desktop();
    pc.commit = (12 * GB, 34 * GB);
    pc.report(SignalId::EvLowCommit, 2004, 1, 180);
    let story = Story::of("Windows had no memory left three minutes ago", pc, 200);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 mem-commit-event early, 14 mem-commit-event, \
         126 mem-commit-event ended, 145 verdict-calm"
    );
}

#[test]
fn a_program_in_the_background_takes_the_processor() {
    let mut pc = Pc::laptop();
    pc.works(WORKER, 1.);
    let story = Story::of("A backup takes the whole processor", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
    assert_eq!(
        story.sentence(),
        "The processor is 100% busy. Saltmarsh Backup is using 96%."
    );
    assert_eq!(story.button(), "Ask Saltmarsh Backup to close");
}

#[test]
fn nobody_offers_to_close_the_app_that_the_user_works_in() {
    let mut pc = Pc::laptop();
    pc.works(IN_FRONT, 1.);
    let mut story = Story::of("The app in front exports a video", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-foreground early, 15 cpu-foreground"
    );
    assert_eq!(
        story.sentence(),
        "Quillbrook Writer is working hard: it is using 96% of the processor."
    );
    assert_eq!(story.button(), "Show Processes");

    // It counts as the app in front for one more minute after the user left it.
    story.pc.behind_since = Some(story.pc.now());
    story.until(200);
    assert!(story.told().ends_with("15 cpu-foreground, 120 cpu-named"));
}

#[test]
fn many_small_apps_take_the_processor_together() {
    let mut pc = Pc::laptop();
    for name in [
        "Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo", "Hazel", "Ivy", "Juniper",
        "Kapok", "Larch",
    ] {
        pc.app(name).cpu = 0.07;
    }
    let story = Story::of("Twelve apps with 7% each", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-many early, 15 cpu-many"
    );
    assert_eq!(
        story.sentence(),
        "The processor is 88% busy. 11 apps share most of the work."
    );
}

#[test]
fn a_device_can_keep_the_processor_busy() {
    let mut pc = Pc::laptop();
    pc.interrupts = (0.3, 0.6);
    let story = Story::of("30% of the processor goes to signals of devices", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-driver early, 15 cpu-driver"
    );

    // All of it on one of 16 logical processors is only 6% of the whole.
    let mut pc = Pc::desktop();
    pc.interrupts = (0.06, 0.95);
    let story = Story::of("The same, all on one of 16 logical processors", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-driver early, 15 cpu-driver"
    );
}

#[test]
fn one_busy_thread_of_the_app_in_front_is_worth_a_note() {
    let mut pc = Pc::laptop();
    let app = pc.app(IN_FRONT);
    (app.cpu, app.thread) = (0.125, 0.99);
    let story = Story::of("The app in front fills one of 8 logical processors", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 15 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "cpu-one-core");
}

#[test]
fn a_part_of_windows_reads_a_hard_disk() {
    let mut pc = Pc::laptop();
    pc.disks = vec![Disk::hard_disk('C')];
    pc.disks[0].is_busy(60.);
    let title = Title::Name("Microsoft Windows Search Indexer".into());
    let part = pc.part("Search", "SearchIndexer.exe", title);
    (part.io, part.disk) = (9e6, 9e6);
    let story = Story::of("Windows makes its list of all files on a hard disk", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy-named early, 15 disk-busy-named"
    );
    assert_eq!(
        story.sentence(),
        "The disk is fully busy. Microsoft Windows Search Indexer is reading and writing the \
         most, 8.6 MB/s."
    );
    assert_eq!(story.button(), "Show Processes");
}

#[test]
fn without_the_service_the_app_only_appears_to_be_the_one() {
    let mut pc = Pc::laptop().without_service();
    pc.disks[0].is_busy(40.);
    let app = pc.app(WORKER);
    (app.io, app.disk) = (80e6, 80e6);
    let story = Story::of("A backup on an SSD, without the service", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy-likely early, 15 disk-busy-likely"
    );

    // It reads ten times as much as the disk: Windows has it in memory.
    let mut pc = Pc::laptop().without_service();
    pc.disks[0].is_busy(40.);
    let app = pc.app(WORKER);
    (app.io, app.disk) = (800e6, 80e6);
    let story = Story::of("The same, but most of it comes from memory", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy early, 15 disk-busy"
    );
}

#[test]
fn a_disk_that_hardly_answers_is_slow() {
    let mut pc = Pc::laptop();
    pc.disks[0].is_busy(5000.);
    (pc.disks[0].reads, pc.disks[0].writes) = (0.2, 0.);
    let story = Story::of("One request every five seconds", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-slow early, 23 disk-slow"
    );
    assert_eq!(
        story.sentence(),
        "A disk is answering very slowly: each request takes 5000 ms."
    );
}

#[test]
fn a_hard_disk_that_copies_large_files_is_busy_and_not_slow() {
    let mut pc = Pc::laptop();
    pc.disks = vec![Disk::hard_disk('C')];
    pc.disks[0].is_busy(200.);
    (pc.disks[0].reads, pc.disks[0].writes) = (40., 0.);
    let app = pc.app(WORKER);
    (app.io, app.disk) = (40. * MB as f64, 40. * MB as f64);
    let story = Story::of("40 requests of 1 MB a second, 200 ms each", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy-named early, 15 disk-busy-named"
    );
}

#[test]
fn a_disk_without_a_letter_can_be_busy() {
    let mut pc = Pc::laptop();
    pc.disks[0].is_busy(40.);
    pc.hide(SignalId::VolMap, Why::SourceFailed);
    pc.hide(SignalId::DiskRoles, Why::SourceFailed);
    let story = Story::of("Nobody knows which drives are on the disk", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 disk-busy early, 15 disk-busy"
    );
}

#[test]
fn a_busy_stick_is_only_a_note() {
    let mut stick = Disk {
        media: Media::Unknown,
        fixed: false,
        windows: false,
        pagefile: false,
        ..Disk::ssd('E')
    };
    stick.is_busy(40.);
    let mut pc = Pc::laptop();
    pc.disks.push(stick);
    pc.front = None;
    let story = Story::of("A USB stick at 40 ms, and no app in front", pc.clone(), 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 15 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "disk-busy-other");

    // The app in front does not use it, so it matters even less.
    pc.front = Some(IN_FRONT);
    let story = Story::of("The same with an app in front", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn the_pc_slows_itself_down() {
    const CURRENT: u32 = 2;
    let mut pc = Pc::laptop();
    pc.works(WORKER, 0.6);
    pc.limit = (0.55, CURRENT);
    let mut story = Story::of("The charger is too weak", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 6 throttle-power early, 31 throttle-power"
    );
    // Without work nobody notices it.
    story.pc.works(WORKER, 0.01);
    story.until(140);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 6 throttle-power early, 31 throttle-power, \
         67 throttle-power ended, 96 verdict-calm"
    );
}

#[test]
fn the_battery_saver_explains_a_slow_pc() {
    let mut pc = Pc::laptop();
    pc.works(WORKER, 0.6);
    pc.mode = PowerMode::Saver;
    pc.power.on_ac = false;
    pc.limit = (0.55, 0);
    let mut story = Story::of("Battery saver while the PC works", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 throttle-saver early, 30 throttle-saver"
    );
    assert_eq!(story.button(), "Open Windows Settings");
    // It ends at once when the user turns it off.
    story.pc.mode = PowerMode::Balanced;
    story.pc.limit = (1., 0);
    story.until(100);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 throttle-saver early, 30 throttle-saver, 61 verdict-unsure-busy"
    );
}
