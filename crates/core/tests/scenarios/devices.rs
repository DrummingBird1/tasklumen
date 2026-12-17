//! The graphics card, the drives, the network, and apps that do not answer.

use super::{
    pc::{GB, MB, Pc},
    story::Story,
};
use tasklumen_core::model::{GpuKind, LinkSpeed, SignalId, Why};

const BROWSER: &str = "Northwind Browser";
const IN_FRONT: &str = "Quillbrook Writer";
const CHAT: &str = "Fernwhistle Chat";
const VIDEO: &str = "Lanternfish Video";

#[test]
fn a_hidden_app_takes_the_graphics_card() {
    let mut pc = Pc::desktop();
    pc.gpus[0].load = 0.99;
    pc.app(VIDEO).gpu = 0.95;
    let mut story = Story::of("An app in the background calculates", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 gpu-busy early, 21 gpu-busy"
    );
    assert_eq!(
        story.sentence(),
        "The graphics card is 99% busy. Lanternfish Video is using the most."
    );
    assert_eq!(story.button(), "Ask Lanternfish Video to close");

    // The user goes to that app, so it is what the user wants.
    story.pc.front = Some(VIDEO);
    story.until(90);
    assert!(
        story.told().ends_with("62 verdict-calm-with-note"),
        "{}",
        story.told()
    );
    assert_eq!(story.also(), "gpu-own");
}

#[test]
fn a_full_screen_game_may_use_the_whole_graphics_card() {
    let mut pc = Pc::desktop();
    pc.gpus[0].load = 1.;
    pc.app(IN_FRONT).gpu = 0.97;
    let story = Story::of("A game in front", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 21 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "gpu-own");
}

#[test]
fn a_busy_graphics_card_without_a_name_is_a_note() {
    let mut pc = Pc::desktop();
    pc.gpus[0].load = 0.98;
    (pc.app(VIDEO).gpu, pc.app(BROWSER).gpu) = (0.5, 0.45);
    let story = Story::of("Two apps share the graphics card", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 21 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "gpu-busy-generic");
}

#[test]
fn the_memory_of_the_graphics_card_can_be_full() {
    let mut pc = Pc::desktop();
    pc.gpus[0].memory = Some((7900 * MB, 8 * GB));
    let story = Story::of("96% of the graphics memory is used", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 gpu-memory early, 21 gpu-memory"
    );
    assert_eq!(
        story.sentence(),
        "Graphics memory is almost full: 7.7 GB of 8 GB."
    );
}

#[test]
fn a_video_call_and_a_neural_processor_are_no_problem() {
    let mut pc = Pc::laptop();
    pc.gpus[0].load = 0.6;
    pc.app(CHAT).gpu = 0.55;
    let mut other = pc.gpus[0];
    (other.kind, other.load) = (GpuKind::Npu, 1.);
    pc.gpus.push(other);
    let story = Story::of("A video call, with a neural processor at 100%", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn a_drive_that_is_almost_full_is_a_note() {
    let mut pc = Pc::laptop();
    (pc.disks[0].free, pc.disks[0].total) = (4 * GB, 256 * GB);
    let story = Story::of("4 GB of 256 GB are free", pc, 30);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm-with-note"
    );
    assert_eq!(story.also(), "space-low");
}

#[test]
fn little_space_is_normal_on_a_small_drive_and_a_large_one_has_enough() {
    for (free, total) in [(60 * GB, 2000 * GB), (4 * GB, 32 * GB)] {
        let mut pc = Pc::laptop();
        (pc.disks[0].free, pc.disks[0].total) = (free, total);
        let title = format!("{} GB of {} GB are free", free / GB, total / GB);
        let story = Story::of(&title, pc, 30);
        assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
    }
    // Windows needs nothing on this one.
    let mut pc = Pc::desktop();
    pc.disks[1].free = 100 * MB;
    let story = Story::of("The drive for photos is full", pc, 30);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn an_app_fills_the_network() {
    const SPEED: f64 = 0.85 * 400e6 / 8.;
    let mut pc = Pc::laptop();
    (pc.net.rx, pc.app(BROWSER).net) = (SPEED, 0.98 * SPEED);
    let story = Story::of("A download at 85% of the link", pc.clone(), 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 net-full-named early, 23 net-full-named"
    );

    pc.service = false;
    let story = Story::of("The same without the service", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 net-full early, 23 net-full"
    );
}

#[test]
fn sending_can_be_slower_than_receiving() {
    let mut pc = Pc::laptop().without_service();
    pc.net.link = LinkSpeed {
        rx: 400_000_000,
        tx: 40_000_000,
    };
    pc.net.tx = 0.85 * 40e6 / 8.;
    let story = Story::of(
        "A backup into the cloud, at 85% of what can be sent",
        pc,
        60,
    );
    assert_eq!(
        story.told(),
        "0 verdict-checking, 3 net-full early, 23 net-full"
    );
}

#[test]
fn much_has_to_be_sent_again() {
    let mut pc = Pc::laptop();
    (pc.net.sent, pc.net.resent) = (200., 17.4);
    let story = Story::of("8% of the segments are sent twice", pc, 60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 25 net-loss"
    );
    assert_eq!(
        story.sentence(),
        "Your network is unreliable: 8% of the data had to be sent again."
    );

    // 3 of 20 in half a minute say nothing about the network.
    let mut pc = Pc::laptop();
    (pc.net.sent, pc.net.resent) = (17. / 30., 3. / 30.);
    let story = Story::of("One server does not answer", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn the_cable_is_pulled_out() {
    let mut story = Story::of("The network goes at second 30", Pc::laptop(), 30);
    story.pc.net.online = false;
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 41 net-offline"
    );
    story.pc.net.online = true;
    story.until(90);
    assert!(
        story.told().ends_with("41 net-offline, 64 verdict-calm"),
        "{}",
        story.told()
    );

    // Whoever never was online does not miss it.
    let mut pc = Pc::laptop();
    pc.net.online = false;
    let story = Story::of("A PC without a network", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn an_app_does_not_answer() {
    let mut story = Story::of("An app in the background hangs", Pc::laptop(), 20);
    story.pc.hangs(BROWSER);
    story.until(60);
    assert_eq!(
        story.told(),
        "0 verdict-checking, 10 verdict-calm, 28 hung-named"
    );
    assert_eq!(story.sentence(), "Northwind Browser is not responding.");
    assert_eq!(story.button(), "Show Processes");

    story.pc.hangs(CHAT);
    story.until(80);
    assert!(
        story.told().ends_with("28 hung-named, 68 hung-many"),
        "{}",
        story.told()
    );

    story.pc.hung.clear();
    story.until(100);
    assert!(
        story.told().ends_with("68 hung-many, 86 verdict-calm"),
        "{}",
        story.told()
    );
}

#[test]
fn some_apps_may_be_silent() {
    let mut pc = Pc::laptop();
    pc.app(BROWSER).suspended = true;
    pc.hangs(BROWSER);
    pc.hangs(CHAT).debugged = true;
    let story = Story::of("One app is asleep, and one stands in a debugger", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
}

#[test]
fn nobody_can_see_the_windows() {
    let mut pc = Pc::laptop();
    pc.hide(SignalId::WinHung, Why::NotSupported);
    let story = Story::of("Windows does not say which windows hang", pc, 60);
    assert_eq!(story.told(), "0 verdict-checking, 10 verdict-calm");
    assert!(story.last().missing.contains(&SignalId::WinHung));
}
