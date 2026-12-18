//! What is said at which second: the first seconds, the calm PC, and how a finding ends.

use super::{
    pc::{GB, MB, Pc},
    story::Story,
};
use tasklumen_core::model::{Media, SignalId, Why};

/// Nobody works with this app.
const WORKER: &str = "Saltmarsh Backup";
const IN_FRONT: &str = "Quillbrook Writer";

fn working(load: f64) -> Pc {
    let mut pc = Pc::laptop();
    pc.works(WORKER, load);
    pc
}

#[test]
fn an_idle_pc_is_called_normal_after_ten_seconds() {
    let mut story = Story::new("Nothing happens", Pc::laptop());
    story.until(120);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn a_busy_processor_is_first_an_early_result() {
    let mut story = Story::new("The processor is at 94% all the time", working(0.94));
    story.until(120);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
}

#[test]
fn an_early_result_that_ends_was_never_a_finding() {
    let mut story = Story::new("94% for the first 8 seconds", working(0.94));
    story.until(8).pc.works(WORKER, 0.01);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 9 verdict-checking, 17 verdict-calm"
    );
}

#[test]
fn a_finding_that_ends_says_so_before_it_goes() {
    let mut story = Story::new("94% for the first 40 seconds", working(0.94));
    story.until(40).pc.works(WORKER, 0.01);
    story.until(90);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named, 47 cpu-named ended, \
         52 verdict-calm"
    );
    // The sentence does not say that the processor is 5% busy.
    assert_eq!(story.at(50).args(), story.at(41).args());
}

#[test]
fn a_short_spike_changes_nothing() {
    let mut story = Story::new("70% from second 12 to 16", Pc::laptop());
    story.until(12).pc.works(WORKER, 0.7);
    story.until(16).pc.works(WORKER, 0.01);
    story.until(60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn a_pc_that_is_busy_below_every_limit_has_no_single_reason() {
    let mut story = Story::new("70% all the time", working(0.7));
    story.until(120);
    assert_eq!(story.told(), "0 verdict-checking, 20 verdict-unsure-busy");

    let mut story = Story::new("50% and 65% in turn, every two seconds", working(0.5));
    for turn in 1..60 {
        let load = if turn % 2 == 0 { 0.5 } else { 0.65 };
        story.until(2 * turn).pc.works(WORKER, load);
    }
    assert_eq!(story.told(), "0 verdict-checking, 20 verdict-unsure-busy");
}

#[test]
fn without_the_processor_nobody_can_say_how_the_pc_is() {
    let mut pc = Pc::laptop();
    pc.hide(SignalId::CpuTotal, Why::SourceFailed);
    let mut story = Story::new("No readings of the processor", pc);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 20 verdict-unsure-missing"
    );
}

#[test]
fn a_hot_processor_is_read_every_five_seconds() {
    const HEAT: u32 = 1;
    let mut pc = working(0.75);
    pc.limit = (0.6, HEAT);
    let mut story = Story::new("The processor is hot", pc);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 6 throttle-heat early, 31 throttle-heat"
    );
}

#[test]
fn a_full_drive_needs_no_time() {
    let mut pc = Pc::laptop();
    pc.disks[0].free = 900 * MB;
    let mut story = Story::new("900 MB free on the drive with Windows", pc);
    story.until(30);
    assert_eq!(story.told(), "0 verdict-checking, 0.15 space-critical");
}

#[test]
fn a_disk_that_answers_nothing_is_busy_and_then_silent() {
    let mut story = Story::new("The disk with Windows stops at second 2", Pc::laptop());
    story.until(2);
    let mut waits = 0.;
    for second in 3..=60 {
        waits += 1000.;
        let disk = &mut story.pc.disks[0];
        disk.is_busy(waits);
        (disk.reads, disk.writes, disk.bytes) = (0., 0., Some(0.));
        story.until(second);
    }
    assert_eq!(
        story.told(),
        "0 verdict-checking, 17 disk-busy, 25 disk-silent"
    );
}

#[test]
fn the_app_in_front_that_hangs_matters_more_than_a_busy_processor() {
    let mut story = Story::new("Full load, then the app in front hangs", working(1.));
    story.until(25).pc.hangs(IN_FRONT);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named, 32 hung-named"
    );
    assert_eq!(story.also(), "cpu-named");

    let mut pc = working(0.94);
    pc.hangs(IN_FRONT);
    let mut story = Story::new("94%, and the app in front hangs until second 7", pc);
    story.until(7).pc.hung.clear();
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 6 hung-named, 12 cpu-named early, 15 cpu-named"
    );
}

#[test]
fn low_memory_comes_before_a_busy_processor() {
    let mut story = Story::new("94%, and memory is low from second 40 on", working(0.94));
    story.until(40);
    runs_low(&mut story.pc);
    story.until(120);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named, 56 mem-low-named"
    );
}

/// 240 MB of 8 GB are free, and the browser has most of the rest.
fn runs_low(pc: &mut Pc) {
    pc.free = 240 * MB;
    pc.pages = 900.;
    pc.page_reads = 400.;
    pc.app("Northwind Browser").private = 3 * GB;
}

#[test]
fn later_there_is_always_an_answer() {
    let mut story = Story::new("Calm, then 94% from second 30 to 90", Pc::laptop());
    story.until(30).pc.works(WORKER, 0.94);
    story.until(90).pc.works(WORKER, 0.01);
    story.until(150);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 45 cpu-named, 97 cpu-named ended, 102 verdict-calm"
    );

    let mut story = Story::new("Calm, then 70% from second 30 on", Pc::laptop());
    story.until(30).pc.works(WORKER, 0.7);
    story.until(90);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 45 verdict-unsure-busy"
    );
}

#[test]
fn a_pause_in_the_readings_is_said_after_a_while() {
    let mut story = Story::new("Calm, then no readings from second 30 to 70", Pc::laptop());
    story.until(30);
    for id in [
        SignalId::CpuTotal,
        SignalId::MemAvailable,
        SignalId::DiskActive,
    ] {
        story.pc.hide(id, Why::SourceFailed);
    }
    story.until(70).pc.hidden.clear();
    story.until(120);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 50 verdict-unsure-missing, \
         71 verdict-unsure-back, 79 verdict-calm"
    );
}

#[test]
fn after_the_question_of_the_user_the_pc_looks_normal_for_five_minutes() {
    let mut story = Story::new("\"It still feels slow\" at second 60", Pc::laptop());
    story.until(60);
    let now = story.pc.now();
    story.engine.user_says_slow(now);
    story.until(420);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 61 verdict-unsure-normal, 360 verdict-calm"
    );
}

#[test]
fn after_a_sleep_it_begins_again() {
    let mut pc = working(0.94);
    pc.disks[0].media = Media::Ssd;
    let mut story = Story::new("94%, and the PC sleeps for an hour at second 60", pc);
    story.until(60).sleeps(3600);
    story.until(3700);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named, 3660 verdict-checking, \
         3663 cpu-named early, 3675 cpu-named"
    );
}

#[test]
fn a_late_frame_is_no_sleep() {
    let mut story = Story::new("94%, and the frames stop for 5 seconds", working(0.94));
    story.until(8).waits(5);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
}
