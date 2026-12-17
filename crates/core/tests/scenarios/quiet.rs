//! What looks bad in one number and is normal. Nobody may be blamed for any of this.

use super::{
    pc::{Disk, GB, MB, Pc},
    story::Story,
};
use tasklumen_core::{
    model::{Media, SignalId, Why},
    rules::{Device, Standing},
};

const IN_FRONT: &str = "Quillbrook Writer";
const WORKER: &str = "Saltmarsh Backup";

/// For a whole minute the PC is calm, and no device stands above its limit.
fn is_calm(title: &str, pc: Pc) {
    let story = Story::of(title, pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
    let over = |device: &Device| device.standing == Some(Standing::Over);
    assert!(
        !story.last().devices.iter().any(over),
        "{:?}",
        story.last().devices
    );
}

#[test]
fn a_large_app_starts_from_a_fast_disk() {
    let mut pc = Pc::laptop();
    (pc.pages, pc.page_reads) = (5000., 900.);
    let app = pc.app(WORKER);
    (app.cpu, app.io, app.disk) = (0.1, 400e6, 400e6);
    pc.disks[0].active = 0.6;
    (pc.disks[0].latency, pc.disks[0].reads) = (0.5, 900.);
    is_calm("A large app starts, and much is read from an SSD", pc);
}

#[test]
fn a_small_share_of_much_memory_is_enough() {
    let mut pc = Pc::laptop().with_memory(128);
    pc.free = 128 * GB * 9 / 100;
    (pc.pages, pc.disks[0].latency) = (900., 0.4);
    is_calm("9% of 128 GB are free", pc);
}

#[test]
fn a_small_pc_is_never_far_from_its_limit() {
    let mut pc = Pc::laptop().with_memory(4);
    pc.free = 4 * GB * 12 / 100;
    is_calm("A PC with 4 GB has nothing to do, and 12% are free", pc);
}

#[test]
fn work_that_gives_way_to_all_other_work() {
    let mut pc = Pc::laptop();
    pc.works(WORKER, 1.);
    pc.app(WORKER).priority = 4;
    is_calm("An app calculates at the lowest priority", pc);
}

#[test]
fn a_fast_disk_at_its_best() {
    let mut pc = Pc::laptop();
    pc.disks[0].is_busy(1.);
    let app = pc.app(WORKER);
    (app.io, app.disk) = (3e9, 3e9);
    is_calm("A copy on an NVMe drive, 100% active at 1 ms", pc);
}

#[test]
fn what_windows_has_in_memory_needs_no_disk() {
    let mut pc = Pc::laptop();
    pc.app(WORKER).io = 2e9;
    is_calm("An app reads the same files again and again", pc);
}

#[test]
fn a_hard_disk_needs_a_moment_to_wake_up() {
    let mut pc = Pc::laptop();
    pc.disks.push(Disk {
        windows: false,
        pagefile: false,
        ..Disk::hard_disk('D')
    });
    pc.app(IN_FRONT).drive = 'D';
    let mut story = Story::of("A hard disk wakes up at second 30", pc, 30);
    for second in 31..=40 {
        let disk = &mut story.pc.disks[1];
        disk.is_busy((second - 30) as f64 * 1000.);
        (disk.reads, disk.writes) = (0., 0.);
        story.until(second);
    }
    let disk = &mut story.pc.disks[1];
    (disk.active, disk.latency, disk.reads) = (0.3, 8., 40.);
    story.until(90);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn a_processor_with_nothing_to_do_runs_slowly() {
    let mut pc = Pc::laptop();
    pc.limit = (0.45, 0);
    is_calm("45% of the normal speed, and nothing to do", pc);
}

#[test]
fn a_virtual_machine_knows_nothing_about_heat() {
    let mut pc = Pc::laptop();
    pc.works(WORKER, 0.55);
    for id in [
        SignalId::ThermalLimit,
        SignalId::ThermalReason,
        SignalId::CpuLimit,
        SignalId::PowerMode,
        SignalId::GpuLoad,
        SignalId::DiskTemp,
    ] {
        pc.hide(id, Why::NotSupported);
    }
    is_calm("A virtual machine with 55% load", pc);
}

#[test]
fn a_disk_of_unknown_type_gets_the_limits_of_a_hard_disk() {
    let mut pc = Pc::laptop();
    pc.disks[0].media = Media::Unknown;
    pc.disks[0].is_busy(11.);
    let app = pc.app(WORKER);
    (app.io, app.disk) = (20e6, 20e6);
    is_calm("11 ms, which would be too much for an SSD", pc);
}

#[test]
fn nobody_is_named_before_windows_says_which_app_it_is() {
    let mut pc = Pc::laptop();
    pc.works(WORKER, 1.);
    pc.app(WORKER).provisional = true;
    let story = Story::of("Nobody knows yet which app it is", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-busy early, 15 cpu-busy"
    );
    assert_eq!(story.last().headline.as_ref().unwrap().subject, None);
}

#[test]
fn little_memory_without_a_wait_is_only_little_memory() {
    let mut pc = Pc::laptop();
    (pc.free, pc.pages) = (700 * MB, 10.);
    is_calm("700 MB of 8 GB are free, and nothing has to wait", pc);
}
