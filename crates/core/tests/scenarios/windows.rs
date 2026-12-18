//! What Windows does by itself: updates, scans for viruses, and the minutes after signing in.

use super::{
    pc::{Disk, Pc},
    story::Story,
};
use tasklumen_core::model::{Mono, SignalId, Title, Why};

const WORKER: &str = "Saltmarsh Backup";

/// What Windows writes into its log.
const UPDATE_BEGINS: u16 = 43;
const UPDATE_IS_DONE: u16 = 19;
const SCAN_BEGINS: u16 = 1000;
const SCAN_IS_DONE: u16 = 1001;

/// An update began two minutes ago.
fn updating() -> Pc {
    let mut pc = Pc::laptop();
    pc.report(SignalId::EvUpdate, UPDATE_BEGINS, 7, 120);
    pc
}

/// A scan began two minutes ago.
fn scanning() -> Pc {
    let mut pc = Pc::laptop();
    pc.report(SignalId::EvDefender, SCAN_BEGINS, 9, 120);
    pc
}

/// On a PC with little memory, Windows puts several services into one process.
fn share_one_process(pc: &mut Pc) {
    let title = Title::SharedHost(3);
    pc.part("Several services", "svchost.exe", title).cpu = 0.7;
    for (service, host) in &mut pc.services {
        if matches!(*service, "wuauserv" | "UsoSvc") {
            *host = "Several services";
        }
    }
    pc.services.push(("Dnscache", "Several services"));
}

#[test]
fn windows_installs_an_update() {
    let mut pc = updating();
    pc.update_worker().cpu = 0.35;
    let mut story = Story::of("An update, and 35% of the processor for it", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 update-installing early, 15 update-installing"
    );
    assert_eq!(
        story.sentence(),
        "Windows is installing updates. It is using 35% of the processor."
    );
    assert_eq!(story.button(), "Open Windows Settings");

    // Windows says that it is done, and goes on working.
    story.pc.report(SignalId::EvUpdate, UPDATE_IS_DONE, 7, 0);
    story.until(90).pc.update_worker().cpu = 0.;
    story.until(170);
    let end = "15 update-installing, 61 update-maintenance, 92 verdict-calm-with-note, \
               99 verdict-calm";
    assert!(story.told().ends_with(end), "{}", story.told());
}

#[test]
fn an_update_can_keep_the_disk_busy() {
    let mut pc = updating();
    let part = pc.part(
        "Windows Update",
        "svchost.exe",
        Title::ServiceHost("Windows Update".into()),
    );
    (part.io, part.disk) = (40e6, 40e6);
    pc.disks[0].is_busy(5.);
    let story = Story::of("An update that reads and writes everything", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 update-installing-disk early, 15 update-installing-disk"
    );
}

#[test]
fn an_update_that_nobody_can_measure_has_no_number() {
    let mut pc = updating();
    share_one_process(&mut pc);
    let story = Story::of("Windows Update shares its process with others", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 update-running early, 15 update-running"
    );

    // Before Windows started the last time, it began with an update and was turned off.
    let mut pc = updating();
    share_one_process(&mut pc);
    pc.last_start = Mono(Pc::BEGINS.0 - 60_000);
    let story = Story::of(
        "The same, but the update began before the last start",
        pc,
        60,
    );
    assert_eq!(story.told(), "0 verdict-checking, 20 verdict-unsure-busy");
}

#[test]
fn a_restart_that_windows_waits_for_is_a_note() {
    let mut pc = Pc::laptop();
    pc.restart_pending = true;
    let story = Story::of("Windows waits for a restart", pc, 30);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "update-restart");
}

#[test]
fn a_small_update_is_over_before_anybody_notices() {
    let mut story = Story::of("New virus definitions at second 30", Pc::laptop(), 30);
    story.pc.report(SignalId::EvUpdate, UPDATE_BEGINS, 7, 0);
    story.pc.update_worker().cpu = 0.4;
    story.until(35);
    story.pc.report(SignalId::EvUpdate, UPDATE_IS_DONE, 7, 0);
    story.pc.update_worker().cpu = 0.;
    story.until(120);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn windows_security_scans_the_files() {
    let mut pc = scanning();
    pc.works("Windows Security", 0.5);
    let mut story = Story::of("A scan", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-scan early, 15 av-scan"
    );
    assert_eq!(story.button(), "Open Windows Security");
    story.pc.report(SignalId::EvDefender, SCAN_IS_DONE, 9, 0);
    story.pc.works("Windows Security", 0.05);
    story.until(90);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-scan early, 15 av-scan, 61 verdict-calm"
    );
}

#[test]
fn a_scan_can_keep_the_disk_busy() {
    let mut pc = scanning();
    pc.disks = vec![Disk::hard_disk('C')];
    pc.disks[0].is_busy(15.);
    let part = pc.part("Windows Security", "MsMpEng.exe", Title::Name("".into()));
    (part.io, part.disk) = (20e6, 20e6);
    let story = Story::of("A scan of a hard disk", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-scan-disk early, 15 av-scan-disk"
    );
}

#[test]
fn a_scan_that_nobody_can_measure_has_no_number() {
    let mut pc = scanning();
    pc.works("Windows Security", 0.7);
    pc.hide(SignalId::SvcPids, Why::AccessDenied);
    let story = Story::of("Nobody knows in which process the scan runs", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-scan-plain early, 15 av-scan-plain"
    );
}

#[test]
fn windows_security_works_without_a_scan() {
    let mut pc = Pc::laptop();
    pc.works("Windows Security", 0.25);
    let story = Story::of("An app unpacks many files, and each one is checked", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 av-busy early, 15 av-busy"
    );
}

#[test]
fn a_scan_from_before_the_last_start_is_over() {
    let mut pc = scanning();
    pc.last_start = Mono(Pc::BEGINS.0 - 60_000);
    pc.part("Windows Security", "MsMpEng.exe", Title::Name("".into()))
        .cpu = 0.12;
    let story = Story::of("The PC was turned off during a scan", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn a_name_alone_does_not_make_a_program_a_part_of_windows() {
    let mut pc = scanning();
    pc.works(WORKER, 0.97);
    pc.app(WORKER).file = "MsMpEng.exe";
    let story = Story::of("A program calls itself MsMpEng.exe", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 cpu-named early, 15 cpu-named"
    );
}

/// Eight apps, 30 seconds after the user signed in.
fn starting() -> Pc {
    let mut pc = Pc::laptop();
    pc.signin = Mono(Pc::BEGINS.0 - 90_000);
    pc.disks = vec![Disk::hard_disk('C')];
    pc.disks[0].is_busy(18.);
    for app in &mut pc.apps {
        app.cpu = 0.;
    }
    for name in [
        "Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo", "Hazel",
    ] {
        let app = pc.app(name);
        (app.cpu, app.io, app.disk) = (0.06, 2e6, 2e6);
    }
    pc
}

#[test]
fn many_apps_start_after_signing_in() {
    let mut story = Story::of("Eight apps start from a hard disk", starting(), 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 startup-busy early, 9 startup-busy"
    );
    assert_eq!(
        story.sentence(),
        "Your PC is still starting up. 8 apps are opening."
    );
    // Ten minutes after signing in, this explains nothing any more.
    story.until(600);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 startup-busy early, 9 startup-busy, 510 verdict-unsure-busy"
    );
}

#[test]
fn waking_up_is_not_signing_in() {
    let mut story = Story::of(
        "Four apps work for 10 seconds after a sleep",
        Pc::laptop(),
        30,
    );
    story.sleeps(3600);
    let apps = ["Alder", "Birch", "Cedar", "Dogwood"];
    for name in apps {
        story.pc.app(name).cpu = 0.19;
    }
    story.until(3640);
    for name in apps {
        story.pc.app(name).cpu = 0.01;
    }
    story.until(3700);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 3630 verdict-checking, 3649 verdict-calm"
    );
}
