//! Normal situations. Each of them looks a little like trouble, and none of them may be reported.

use crate::sim::{
    Pc, Scenario, app, disk, pc, scan_begins, service, update_begins, update_is_installed,
    windows_part,
};

const HOUR: u64 = 3600;

pub(super) fn scenarios() -> Vec<Scenario> {
    let mut all = everyday();
    all.extend(processor_and_graphics());
    all.extend(memory());
    all.extend(disks_and_drives());
    all.extend(windows_itself());
    all.extend(network_and_windows());
    all
}

fn everyday() -> Vec<Scenario> {
    vec![
        Scenario::on(Pc::laptop(), "an ordinary laptop").lasts(600),
        Scenario::on(Pc::desktop(), "an ordinary desktop PC").lasts(600),
        Scenario::on(Pc::old(), "an old PC with Windows 10").lasts(600),
        Scenario::on(Pc::virtual_machine(), "a small virtual machine").lasts(600),
        Scenario::on(Pc::workstation(), "a PC with 96 processors"),
        Scenario::on(Pc::tablet(), "a small tablet on battery").lasts(600),
        Scenario::on(Pc::desktop().at_rest(), "nobody uses the PC").lasts(600),
        Scenario::on(
            Pc::laptop().with_silent_graphics(),
            "graphics that say nothing",
        ),
    ]
}

fn processor_and_graphics() -> Vec<Scenario> {
    let browser = app("Northwind Browser");
    let build = app("Ironwren Build");
    let game = app("Marshlight Racers");
    let call = app("Brackenlight Meetings");
    let render = app("Lanternfish Video");
    vec![
        Scenario::on(
            Pc::desktop(),
            "a build on all processors that waits for everybody else",
        )
        .from(5, build.runs())
        .from(5, build.takes_spare_processor(1.0))
        .from(5, build.reads_and_writes('C', 18.0, 30.0))
        .lasts(120),
        Scenario::on(Pc::desktop(), "a game in full screen")
            .from(3, game.runs())
            .from(3, game.is_in_front())
            .from(8, game.takes_graphics(0.87))
            .from(8, game.takes_processor(0.34))
            .lasts(120),
        Scenario::on(Pc::laptop(), "a short peak").during(20..22, render.takes_processor(1.0)),
        Scenario::on(Pc::laptop(), "pages that take a moment to open")
            .during(20..25, browser.takes_processor(0.95))
            .during(40..45, browser.takes_processor(0.95)),
        Scenario::on(Pc::laptop(), "a video call")
            .always(call.is_in_front())
            .from(5, call.takes_processor(0.16))
            .from(5, call.takes_graphics(0.3))
            .from(5, call.plays_video(0.6))
            .from(5, call.downloads(0.006))
            .from(5, call.uploads(0.004))
            .lasts(120),
        Scenario::on(Pc::laptop(), "the AI processor works")
            .from(5, app("Orchardline Photos").takes_ai_processor(1.0)),
        Scenario::on(
            Pc::laptop(),
            "a processor that saves power because there is little to do",
        )
        .always(pc().is_slowed_by_power(0.4))
        .lasts(90),
        Scenario::on(
            Pc::laptop(),
            "it stays slow for a while after the work is done",
        )
        .during(5..35, call.takes_processor(0.55))
        .from(20, pc().is_slowed_by_heat(0.75))
        .lasts(120),
        Scenario::on(
            Pc::virtual_machine(),
            "work in a virtual machine that measures no heat",
        )
        .from(5, browser.takes_processor(0.3))
        .lasts(90),
        Scenario::on(
            Pc::laptop().on_battery(0.15),
            "battery saver while little happens",
        )
        .always(pc().saves_battery())
        .lasts(120),
    ]
}

fn memory() -> Vec<Scenario> {
    let studio = app("Paperlark Studio");
    let browser = app("Northwind Browser");
    let mut all = vec![
        Scenario::on(Pc::tablet(), "a tablet with little but enough memory")
            .always(pc().is_full_up_to_mib(500))
            .lasts(120),
        Scenario::on(Pc::workstation(), "128 GB, and a tenth of it is left")
            .always(pc().is_full_up_to_mib(11_800)),
        Scenario::on(Pc::desktop(), "a big app starts")
            .from(20, studio.runs())
            .during(20..26, studio.reads('C', 620.0))
            .during(20..26, studio.takes_processor(0.3))
            .during(20..28, pc().pages(5000.0)),
        Scenario::on(
            Pc::laptop(),
            "an app that takes memory for 20 minutes and then has enough",
        )
        .during(0..20 * 60, app("Mossgate Code").grows_by_mib(400))
        .lasts(2 * HOUR),
        Scenario::on(Pc::laptop(), "tabs are opened and closed")
            .during(600..1800, browser.holds_mib(4300))
            .during(1800..2700, browser.holds_mib(3400))
            .during(2700..4500, browser.holds_mib(4700))
            .during(4500..5400, browser.holds_mib(3600))
            .lasts(2 * HOUR),
    ];
    for (minutes, speed, name) in [
        (3, 10_240, "a project of 3 GB is loaded in three minutes"),
        (25, 1_229, "a project of 3 GB is loaded in 25 minutes"),
        (45, 683, "a project of 3 GB is loaded in 45 minutes"),
    ] {
        all.push(
            Scenario::on(Pc::desktop(), name)
                .during(60..60 + minutes * 60, studio.grows_by_mib(speed))
                .lasts(2 * HOUR),
        );
    }
    all
}

fn disks_and_drives() -> Vec<Scenario> {
    let explorer = windows_part("explorer.exe");
    vec![
        Scenario::on(Pc::desktop(), "a large file is copied on a fast SSD")
            .from(5, explorer.reads_and_writes('C', 900.0, 900.0))
            .from(5, disk('C').is_busy(1.0, 1.0)),
        Scenario::on(Pc::laptop(), "a program reads what is still in memory")
            .from(5, app("Mossgate Code").reads_from_memory(1500.0)),
        Scenario::on(Pc::old().at_rest(), "an old and slow disk at rest").lasts(120),
        Scenario::on(
            Pc::desktop(),
            "a hard disk that has slept has to turn first",
        )
        .during(20..30, disk('D').is_stuck())
        .from(30, app("Orchardline Photos").reads('D', 12.0)),
        Scenario::on(
            Pc::desktop().with_drive('D', 1_907_000, 60_000),
            "60 GB of 2 TB left",
        ),
        Scenario::on(Pc::tablet(), "4 GB of a 32 GB tablet left"),
    ]
}

fn windows_itself() -> Vec<Scenario> {
    let defender = service("WinDefend");
    vec![
        Scenario::on(
            Pc::desktop().started_before(40, 14),
            "right after the start of Windows on a fast PC",
        )
        .lasts(120),
        Scenario::on(Pc::laptop(), "the laptop was closed for a while")
            .during(30..400, pc().sleeps())
            .lasts(460),
        Scenario::on(Pc::desktop(), "somebody else signs in too")
            .from(20, pc().gets_another_person()),
        Scenario::on(Pc::laptop(), "the antivirus gets new definitions")
            .at(20, update_begins(5))
            .during(21..26, service("wuauserv").takes_processor(0.2))
            .during(23..27, defender.takes_processor(0.3))
            .at(27, update_is_installed(5)),
        Scenario::on(
            Pc::desktop().started_before(30 * HOUR, 30 * HOUR - 60),
            "an update from yesterday whose end was never reported",
        )
        .earlier(26 * HOUR, update_begins(3))
        .during(10..40, app("Northwind Browser").takes_processor(0.3)),
        Scenario::on(
            Pc::laptop().started_before(1200, 1150),
            "a scan that the restart has interrupted",
        )
        .earlier(1500, scan_begins(2)),
        Scenario::on(
            Pc::laptop(),
            "a program with the file name of the antivirus",
        )
        .always(app("Quickmend Tuner").takes_processor(0.24))
        .lasts(90),
    ]
}

fn network_and_windows() -> Vec<Scenario> {
    const MBIT: u64 = 1_000_000;
    let weather = app("Gustavane Weather");
    let planner = app("Dovecote Planner");
    vec![
        Scenario::on(
            Pc::laptop().with_link(100 * MBIT, 100 * MBIT),
            "a VPN that carries everything a second time",
        )
        .always(service("KestrelgateSvc").carries_everything())
        .from(5, app("Harbor Sync").downloads(0.46)),
        Scenario::on(
            Pc::laptop().left_alone(),
            "some of the few things that are sent get lost",
        )
        .from(5, pc().sends_again(0.15)),
        Scenario::on(Pc::laptop(), "Windows has put an app to sleep")
            .always(weather.is_suspended())
            .from(5, weather.hangs()),
        Scenario::on(Pc::desktop(), "an app stands still in a debugger")
            .always(planner.is_debugged())
            .from(5, planner.hangs()),
    ]
}
