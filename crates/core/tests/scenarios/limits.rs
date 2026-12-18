//! How much each finding counts at its limit and above it, and when a cause explains a symptom.

use super::{
    pc::{Disk, GB, MB, Pc},
    story::Story,
};
use tasklumen_core::{
    model::{Media, Mono, PowerMode, SignalId, Title, Why},
    rules::Verdict,
};

const BROWSER: &str = "Northwind Browser";
const IN_FRONT: &str = "Quillbrook Writer";
const VIDEO: &str = "Lanternfish Video";
const WORKER: &str = "Saltmarsh Backup";

/// The headline and the lines below it, each with its score.
fn weights(verdict: &Verdict) -> String {
    let headline = verdict.headline.iter();
    let headline = headline.map(|one| format!("{} {:.1}", one.variant, one.score));
    let also = verdict.also.iter();
    let also = also.map(|one| format!("also {} {:.1}", one.variant, one.score));
    headline.chain(also).collect::<Vec<_>>().join(", ")
}

/// The same without the scores.
fn names(verdict: &Verdict) -> String {
    let headline = verdict
        .headline
        .iter()
        .map(|one| one.variant.name().to_owned());
    let also = verdict.also.iter();
    let also = also.map(|one| format!("also {}", one.variant));
    headline.chain(also).collect::<Vec<_>>().join(", ")
}

#[track_caller]
fn weighs(title: &str, pc: Pc, expected: &str) {
    let story = Story::of(title, pc, 40);
    assert_eq!(weights(story.last()), expected, "{title}");
}

#[track_caller]
fn finds(title: &str, pc: Pc, expected: &str) {
    let story = Story::of(title, pc, 40);
    assert_eq!(names(story.last()), expected, "{title}");
}

/// The whole processor is at exactly this load, and one app makes most of it.
fn working(app: &'static str, load: f64) -> Pc {
    let mut pc = Pc::laptop();
    pc.works(app, load);
    pc.cpu = Some(load);
    pc
}

/// A part of Windows, which is there already.
fn part<'a>(pc: &'a mut Pc, name: &'static str) -> &'a mut super::pc::App {
    pc.part(name, "svchost.exe", Title::Name("".into()))
}

#[test]
fn processor() {
    weighs("85%", working(WORKER, 0.85), "cpu-named 38.0");
    weighs("94%", working(WORKER, 0.94), "cpu-named 60.8");
    weighs("100%", working(WORKER, 1.), "cpu-named 76.0");
    let own = "cpu-foreground";
    weighs(
        "85% in front",
        working(IN_FRONT, 0.85),
        &format!("{own} 45.6"),
    );
    weighs(
        "94% in front",
        working(IN_FRONT, 0.94),
        &format!("{own} 73.0"),
    );
    weighs(
        "100% in front",
        working(IN_FRONT, 1.),
        &format!("{own} 91.2"),
    );

    let mut pc = working(WORKER, 0.94);
    pc.app(WORKER).provisional = true;
    weighs("94%, and nobody knows the app yet", pc, "cpu-busy 60.8");

    let mut pc = Pc::laptop();
    pc.interrupts = (0.15, 0.15);
    weighs("15% for signals of devices", pc, "cpu-driver 52.3");

    let mut pc = Pc::laptop();
    (pc.app(IN_FRONT).cpu, pc.app(IN_FRONT).thread) = (0.125, 0.95);
    weighs("One thread at 95%", pc, "also cpu-one-core 28.5");
}

#[test]
fn disk() {
    let busy = |media, latency, front| {
        let mut pc = Pc::laptop();
        pc.disks[0].media = media;
        pc.disks[0].is_busy(latency);
        pc.front = front;
        pc
    };
    for (kind, media, latency, score, in_front) in [
        ("hard disk", Media::Hdd, 25., "40.5", "48.6"),
        ("hard disk", Media::Hdd, 60., "59.4", "71.3"),
        ("SSD", Media::Ssd, 10., "40.5", "48.6"),
        ("SSD", Media::Ssd, 40., "81.0", "97.2"),
        (
            "disk of an unknown type",
            Media::Unknown,
            25.,
            "36.0",
            "43.2",
        ),
    ] {
        let title = format!("A {kind} at {latency} ms");
        weighs(
            &title,
            busy(media, latency, None),
            &format!("disk-busy {score}"),
        );
        let title = format!("{title} that the app in front uses");
        let expected = format!("disk-busy {in_front}");
        weighs(&title, busy(media, latency, Some(IN_FRONT)), &expected);
    }

    let mut pc = Pc::laptop();
    let disk = &mut pc.disks[0];
    (disk.active, disk.latency, disk.bytes) = (0.6, 110., Some(5. * MB as f64));
    (disk.reads, disk.writes) = (10., 10.);
    weighs(
        "110 ms for 20 requests a second",
        pc.clone(),
        "disk-slow 97.2",
    );
    pc.front = None;
    weighs("The same without an app in front", pc, "disk-slow 81.0");

    let stick = |latency, front| {
        let mut pc = busy(Media::Ssd, 0.4, front);
        pc.disks[0].active = 0.02;
        let mut stick = Disk {
            media: Media::Unknown,
            fixed: false,
            windows: false,
            pagefile: false,
            reads: 200.,
            ..Disk::ssd('E')
        };
        stick.is_busy(latency);
        pc.disks.push(stick);
        pc
    };
    weighs(
        "A stick at 40 ms",
        stick(40., None),
        "also disk-busy-other 21.6",
    );
    weighs(
        "A stick at 200 ms",
        stick(200., None),
        "also disk-busy-other 36.0",
    );
    weighs(
        "40 ms, and the app in front is elsewhere",
        stick(40., Some(IN_FRONT)),
        "",
    );
    let title = "200 ms, and the app in front is elsewhere";
    weighs(
        title,
        stick(200., Some(IN_FRONT)),
        "also disk-busy-other 21.6",
    );
}

#[test]
fn limited_processor() {
    const HEAT: u32 = 1;
    for (limit, score) in [(0.7999, "34.0"), (0.5499, "60.6"), (0.4, "76.5")] {
        let mut pc = working(WORKER, 0.6);
        pc.limit = (limit, HEAT);
        let title = format!("The processor is hot and may only use {limit}");
        weighs(&title, pc, &format!("throttle-heat {score}"));
    }
    let mut pc = working(WORKER, 0.6);
    (pc.mode, pc.limit) = (PowerMode::Saver, (0.55, 0));
    weighs("Battery saver", pc, "throttle-saver 33.3");
}

/// The part of Windows Update that runs in a process of its own, or the program that it starts.
fn updating(is_open: bool, load: f64, by_program: bool) -> Pc {
    let mut pc = Pc::laptop();
    if is_open {
        pc.report(SignalId::EvUpdate, 43, 7, 120);
    }
    part(&mut pc, "Windows Update").cpu = 0.;
    part(&mut pc, "Update Orchestrator").cpu = 0.;
    if by_program {
        pc.update_worker().cpu = load;
    } else {
        part(&mut pc, "Windows Update").cpu = load;
    }
    pc
}

/// This part of Windows makes `share` of what is read and written, and the disk is busy.
fn reading(pc: &mut Pc, name: &'static str, share: f64) {
    pc.disks[0].is_busy(5.);
    let rates = [(name, share), ("Windows Explorer", 1. - share)];
    for (name, share) in rates {
        let part = part(pc, name);
        (part.io, part.disk) = (20e6 * share, 20e6 * share);
    }
}

#[test]
fn updates() {
    for (load, scores) in [
        (0.15, ["34.0", "30.0", "26.0", "24.0"]),
        (0.35, ["47.3", "41.7", "36.1", "33.4"]),
        (0.6, ["63.8", "56.3", "48.8", "45.0"]),
    ] {
        let cases = [(true, false), (true, true), (false, false), (false, true)];
        for ((is_open, by_program), score) in cases.into_iter().zip(scores) {
            let who = if by_program {
                "The program"
            } else {
                "The service"
            };
            let open = if is_open { "with" } else { "without" };
            let title = format!("{who} for updates uses {load}, {open} an update");
            let name = if is_open {
                "update-installing"
            } else {
                "update-maintenance"
            };
            let place = if score < "30.0" { "also " } else { "" };
            let expected = format!("{place}{name} {score}");
            weighs(&title, updating(is_open, load, by_program), &expected);
        }
    }
    for (is_open, expected) in [
        (true, "update-installing-disk 45.9"),
        (false, "update-maintenance-disk 35.1"),
    ] {
        let mut pc = updating(is_open, 0., false);
        reading(&mut pc, "Windows Update", 0.5);
        weighs("Updates do half of the reading and writing", pc, expected);
    }

    let mut pc = updating(true, 0., false);
    pc.works(WORKER, 0.7);
    pc.hide(SignalId::SvcPids, Why::AccessDenied);
    weighs("Nobody can measure the update", pc, "update-running 32.5");

    let mut pc = Pc::laptop();
    pc.restart_pending = true;
    weighs(
        "Windows waits for a restart",
        pc,
        "also update-restart 19.0",
    );
}

#[test]
fn scans() {
    const SECURITY: &str = "Windows Security";
    let scanning = || {
        let mut pc = Pc::laptop();
        pc.report(SignalId::EvDefender, 1000, 9, 120);
        pc
    };
    for (load, score) in [(0.1, "38.0"), (0.35, "54.6"), (0.6, "71.3")] {
        let mut pc = scanning();
        part(&mut pc, SECURITY).cpu = load;
        let title = format!("A scan uses {load}");
        weighs(&title, pc, &format!("av-scan {score}"));
    }
    let mut pc = scanning();
    part(&mut pc, SECURITY).cpu = 0.;
    reading(&mut pc, SECURITY, 0.5);
    weighs("A scan does half of the reading", pc, "av-scan-disk 51.3");

    let mut pc = Pc::laptop();
    part(&mut pc, SECURITY).cpu = 0.15;
    weighs("15% without a scan", pc, "av-busy 37.0");

    let mut pc = scanning();
    pc.works(WORKER, 0.7);
    pc.hide(SignalId::SvcPids, Why::AccessDenied);
    weighs("Nobody can measure the scan", pc, "av-scan-plain 32.5");
}

#[test]
fn graphics() {
    let busy = |load, apps: &[(&'static str, f64)]| {
        let mut pc = Pc::desktop();
        pc.gpus[0].load = load;
        for (name, load) in apps {
            pc.app(name).gpu = *load;
        }
        pc
    };
    let hidden = [(VIDEO, 0.9)];
    weighs(
        "95% for a hidden app",
        busy(0.9501, &hidden),
        "gpu-busy 34.0",
    );
    weighs("100% for a hidden app", busy(1., &hidden), "gpu-busy 46.8");
    let two = [(VIDEO, 0.5), (BROWSER, 0.45)];
    weighs(
        "99% for two apps",
        busy(0.99, &two),
        "also gpu-busy-generic 44.2",
    );
    let own = [(IN_FRONT, 0.97)];
    weighs("99% for a game", busy(0.99, &own), "also gpu-own 20.4");
    let mut pc = Pc::desktop();
    pc.gpus[0].memory = Some((7783 * MB, 8 * GB));
    weighs("95% of the graphics memory", pc, "gpu-memory 46.8");
}

#[test]
fn start() {
    for (since, score) in [(30, "45.1"), (150, "38.7"), (300, "30.6")] {
        let mut pc = Pc::laptop();
        pc.signin = Mono(Pc::BEGINS.0 + 20_000 - since * 1000);
        for app in &mut pc.apps {
            app.cpu = 0.;
        }
        for name in ["Alder", "Birch", "Cedar", "Dogwood", "Elm"] {
            pc.app(name).cpu = 0.15;
        }
        let title = format!("Five apps open, {since} seconds after signing in");
        let story = Story::of(&title, pc, 20);
        let expected = format!("startup-busy {score}");
        assert_eq!(weights(story.last()), expected, "{title}");
    }
}

#[test]
fn drives() {
    for (free, expected) in [
        (4 * GB, "also space-low 20.0"),
        (900 * MB, "space-critical 60.0"),
        (400 * MB, "space-critical 80.0"),
    ] {
        let mut pc = Pc::laptop();
        (pc.disks[0].free, pc.disks[0].total) = (free, 256 * GB);
        weighs(&format!("{} MB are free", free / MB), pc, expected);
    }
}

#[test]
fn network() {
    const SPEED: f64 = 0.8 * 400e6 / 8.;
    let download = |app: &'static str| {
        let mut pc = Pc::laptop();
        (pc.net.rx, pc.app(app).net) = (SPEED, SPEED);
        pc
    };
    weighs("80% of the link", download(WORKER), "net-full-named 46.8");
    weighs("80% in front", download(IN_FRONT), "net-full-named 56.1");
    let title = "80% without the service";
    weighs(title, download(WORKER).without_service(), "net-full 35.8");

    for (resent, score) in [(10.02, "32.5"), (16., "38.4"), (30., "52.0")] {
        let mut pc = Pc::laptop();
        (pc.net.sent, pc.net.resent) = (200. - resent, resent);
        let title = format!("{resent} of 200 segments are sent again");
        weighs(&title, pc, &format!("net-loss {score}"));
    }

    let mut story = Story::of("The network goes", Pc::laptop(), 10);
    story.pc.net.online = false;
    story.until(40);
    assert_eq!(weights(story.last()), "net-offline 40.5");
}

#[test]
fn silent_apps() {
    for (app, minimized, score) in [
        (BROWSER, false, "66.5"),
        (BROWSER, true, "42.8"),
        (IN_FRONT, false, "96.9"),
        (IN_FRONT, true, "51.3"),
    ] {
        let mut pc = Pc::laptop();
        pc.hangs(app).minimized = minimized;
        let place = if minimized { ", minimized" } else { "" };
        let title = format!("{app} hangs{place}");
        weighs(&title, pc, &format!("hung-named {score}"));
    }
}

/// The limits of this rule depend on how much memory the PC has.
#[test]
fn memory() {
    /// The time of the disk that the pages take.
    fn paging(pc: &mut Pc, share: f64) {
        pc.pages = share * 1000. / pc.disks[0].latency;
    }
    for (gb, at_limit, worse, empty) in [
        (8, ["37.8", "45.4"], ["81.0", "97.2"], ["59.5", "71.4"]),
        (16, ["37.8", "45.4"], ["81.0", "97.2"], ["77.8", "93.3"]),
        (32, ["37.8", "45.4"], ["81.0", "97.2"], ["86.9", "104.2"]),
        (64, ["58.5", "70.2"], ["81.0", "97.2"], ["90.0", "108.0"]),
    ] {
        let low = (gb * GB / 10).min(4 * GB) - MB;
        for (free, pages, scores) in [
            (low, 0.11, at_limit),
            (gb * GB * 3 / 100, 0.35, worse),
            (499 * MB, 0.008, empty),
        ] {
            let title = format!("{} MB of {gb} GB are free, paging {pages}", free / MB);
            let mut pc = Pc::laptop().with_memory(gb);
            pc.free = free;
            paging(&mut pc, pages);
            weighs(&title, pc.clone(), &format!("mem-low {}", scores[0]));
            // The app in front has most of it.
            pc.app(IN_FRONT).private = gb * GB * 4 / 10;
            weighs(&title, pc, &format!("mem-low-named {}", scores[1]));
        }
        let mut pc = Pc::laptop().with_memory(gb);
        let limit = gb * GB * 3 / 2;
        pc.commit = (limit * 9 / 10 + 1024, limit);
        let title = format!("90% of all memory is promised, with {gb} GB");
        weighs(&title, pc, "mem-commit 36.0");
    }

    // What is normal on a very small PC and on a very large one.
    for (gb, percent) in [(4, 12), (128, 9)] {
        let mut pc = Pc::laptop().with_memory(gb);
        pc.free = gb * GB * percent / 100;
        let title = format!("{percent}% of {gb} GB are free");
        weighs(&title, pc, "");
    }
}

/// A part of the load, with many small apps that make the rest of 90%.
fn sharing(mut pc: Pc, name: &'static str, share: f64) -> Pc {
    const REST: [&str; 8] = [
        "Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo", "Hazel",
    ];
    for app in &mut pc.apps {
        app.cpu = 0.;
    }
    for rest in REST {
        pc.app(rest).cpu = 0.9 * (1. - share) / REST.len() as f64;
    }
    part(&mut pc, name).cpu = 0.9 * share;
    pc.cpu = Some(0.9);
    pc
}

#[test]
fn what_makes_half_of_the_load_explains_it() {
    let update = |share| sharing(updating(true, 0., false), "Windows Update", share);
    finds(
        "51% of the load is an update",
        update(0.51),
        "update-installing",
    );
    let title = "49% of the load is an update";
    finds(title, update(0.49), "update-installing, also cpu-many");

    let mut pc = Pc::laptop();
    pc.report(SignalId::EvDefender, 1000, 9, 120);
    let scan = |share| sharing(pc.clone(), "Windows Security", share);
    finds("51% of the load is a scan", scan(0.51), "av-scan");
    finds(
        "49% of the load is a scan",
        scan(0.49),
        "av-scan, also cpu-many",
    );
}

#[test]
fn what_makes_half_of_the_reading_explains_a_busy_disk() {
    let update = |share| {
        let mut pc = updating(true, 0., false);
        reading(&mut pc, "Windows Update", share);
        pc.disks[0].is_busy(40.);
        pc
    };
    finds(
        "51% is for an update",
        update(0.51),
        "update-installing-disk",
    );
    let title = "49% is for an update";
    finds(
        title,
        update(0.49),
        "disk-busy, also update-installing-disk",
    );

    // The update works on the disk with Windows. It does not explain another disk.
    let mut pc = update(0.51);
    pc.disks[0].is_busy(5.);
    let mut other = Disk {
        windows: false,
        pagefile: false,
        ..Disk::hard_disk('D')
    };
    other.is_busy(60.);
    pc.disks.push(other);
    pc.app(IN_FRONT).drive = 'D';
    let title = "51% is for an update, and another disk is busy";
    finds(title, pc, "disk-busy, also update-installing-disk");

    let scan = |share| {
        let mut pc = Pc::laptop();
        pc.report(SignalId::EvDefender, 1000, 9, 120);
        reading(&mut pc, "Windows Security", share);
        pc.disks[0].is_busy(40.);
        pc
    };
    finds("51% is for a scan", scan(0.51), "av-scan-disk");
    finds(
        "49% is for a scan",
        scan(0.49),
        "disk-busy, also av-scan-disk",
    );
}

#[test]
fn little_memory_explains_a_disk_that_stands_in_for_it() {
    let low = |page_reads| {
        let mut pc = Pc::laptop();
        pc.free = 240 * MB;
        pc.disks[0].is_busy(40.);
        (pc.disks[0].reads, pc.disks[0].writes) = (20., 5.);
        (pc.pages, pc.page_reads) = (page_reads, page_reads);
        pc
    };
    finds("41% of the reads are for memory", low(8.2), "mem-low");
    finds(
        "39% of the reads are for memory",
        low(7.8),
        "disk-busy, also mem-low",
    );
}

#[test]
fn the_start_explains_the_load_if_nobody_makes_half_of_it() {
    let starting = |share: f64| {
        let mut pc = Pc::laptop();
        pc.signin = Mono(Pc::BEGINS.0 - 90_000);
        for app in &mut pc.apps {
            app.cpu = 0.;
        }
        pc.app("Alder").cpu = 0.9 * share;
        // It comes close to the first one, so that nobody leads clearly.
        pc.app("Birch").cpu = 0.9 * 0.4;
        pc.app("Cedar").cpu = 0.9 * (0.6 - share);
        pc.cpu = Some(0.9);
        pc
    };
    finds(
        "One of the new apps makes 49%",
        starting(0.49),
        "startup-busy",
    );
    let title = "One of the new apps makes 51%";
    finds(title, starting(0.51), "cpu-many, also startup-busy");
}

#[test]
fn an_update_explains_a_start_that_goes_on() {
    for (update, expected) in [
        (0.52, "update-maintenance"),
        (0.48, "startup-busy, also update-maintenance"),
    ] {
        let mut pc = Pc::laptop();
        pc.signin = Mono(Pc::BEGINS.0 - 60_000);
        for app in &mut pc.apps {
            app.cpu = 0.;
        }
        let names = ["Alder", "Birch", "Cedar", "Dogwood"];
        for name in names {
            pc.app(name).cpu = 0.19;
        }
        let title = format!("Four apps open, and then an update makes {update} of the load");
        let mut story = Story::of(&title, pc, 20);
        for name in names {
            story.pc.app(name).cpu = 0.76 * (1. - update) / 4.;
        }
        story.pc.update_worker().cpu = 0.76 * update;
        story.until(60);
        assert_eq!(names_of(&story), expected, "{title}");
    }
}

fn names_of(story: &Story) -> String {
    names(story.last())
}
