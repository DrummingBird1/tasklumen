//! One thing slows the PC down, and the rules have to say what.

use crate::{
    model::SignalId,
    rules::VariantId as V,
    sim::{
        Pc, Scenario, app, disk, memory_runs_out, pc, scan_begins, scan_ends, service,
        update_begins, windows_part,
    },
};

pub(super) fn memory() -> Vec<Scenario> {
    let mut all = vec![
        Scenario::on(
            Pc::laptop().with_memory(8),
            "a browser with far too many tabs",
        )
        .from(5, app("Northwind Browser").fills_memory_up_to_mib(420))
        .from(5, pc().pages(4200.0))
        .from(5, disk('C').is_busy(0.55, 1.6))
        .ends_with(V::MemLowNamed),
        Scenario::on(
            Pc::laptop().with_memory(8),
            "an app that never gives memory back",
        )
        .always(app("Fernwhistle Chat").grows_by_mib(250))
        .from(6000, pc().pages(2600.0))
        .lasts(7800)
        .ends_with(V::MemLowGrowing),
        Scenario::on(
            Pc::laptop().with_memory(8),
            "two big apps and little memory",
        )
        .always(app("Northwind Browser").holds_mib(1700))
        .always(app("Quillbrook Writer").holds_mib(1650))
        .from(5, pc().is_full_up_to_mib(430))
        .from(5, pc().pages(3800.0))
        .ends_with(V::MemLow),
        Scenario::on(
            Pc::laptop().with_page_file(512),
            "an app reserves memory that the small page file cannot cover",
        )
        .from(5, app("Plumewright Translate").reserves_up_to(0.95))
        .ends_with(V::MemCommit),
        Scenario::on(Pc::laptop(), "Windows itself reports that memory runs out")
            .at(12, memory_runs_out())
            .ends_with(V::MemCommitEvent),
    ];
    // Just past the limits, which depend on how much is installed: while Windows uses the page
    // file, and when next to nothing is left.
    for (gib, left, name) in [
        (8, 770, "8 GB, a little less than a tenth left"),
        (16, 1560, "16 GB, a little less than a tenth left"),
        (32, 3100, "32 GB, a little less than a tenth left"),
        (64, 3700, "64 GB, a little less than 4 GB left"),
    ] {
        all.push(
            Scenario::on(Pc::laptop().with_memory(gib), name)
                .from(5, app("Marrowstone Paint").fills_memory_up_to_mib(left))
                .from(5, pc().pages(420.0))
                .from(5, disk('C').is_busy(0.2, 0.4))
                .ends_with(V::MemLowNamed),
        );
    }
    for (gib, left, name) in [
        (8, 470, "8 GB, less than 500 MB left"),
        (16, 470, "16 GB, less than 500 MB left"),
        (64, 620, "64 GB, less than one percent left"),
    ] {
        all.push(
            Scenario::on(Pc::laptop().with_memory(gib), name)
                .from(5, app("Marrowstone Paint").fills_memory_up_to_mib(left))
                .ends_with(V::MemLowNamed),
        );
    }
    all
}

pub(super) fn processor() -> Vec<Scenario> {
    let render = app("Lanternfish Video");
    let mut many = Scenario::on(Pc::laptop(), "many small apps work at the same time");
    for name in [
        "Harbor Sync",
        "Tidewater Mail",
        "Fernwhistle Chat",
        "Tambourelle Music",
        "Saltmarsh Backup",
        "Wrenfield Passwords",
        "Pixelwharf Launcher",
        "Emberlane Wallpaper",
    ] {
        many = many.from(5, app(name).takes_processor(0.118));
    }
    vec![
        Scenario::on(
            Pc::desktop(),
            "a video is made while the user does something else",
        )
        .from(5, render.takes_processor(0.9))
        .ends_with(V::CpuNamed),
        Scenario::on(Pc::desktop(), "the user waits for a video")
            .always(render.is_in_front())
            .from(5, render.takes_processor(0.93))
            .ends_with(V::CpuForeground),
        many.ends_with(V::CpuMany),
        Scenario::on(Pc::laptop(), "a busy processor, and no list of processes")
            .from(5, app("Brackenlight Meetings").takes_processor(0.93))
            .always(pc().hides(SignalId::ProcList))
            .ends_with(V::CpuBusy),
        Scenario::on(Pc::laptop(), "a driver that interrupts all the time")
            .from(5, pc().loses_to_interrupts(0.24))
            .ends_with(V::CpuDriver),
        Scenario::on(Pc::desktop(), "a driver that keeps one processor busy")
            .from(5, pc().loses_one_processor_to_interrupts(0.93))
            .ends_with(V::CpuDriver),
        Scenario::on(Pc::desktop(), "a big table is calculated on one processor")
            .always(app("Brightacre Sheets").is_in_front())
            .from(5, app("Brightacre Sheets").keeps_one_thread_busy())
            .and_also(V::CpuOneCore),
        Scenario::on(
            Pc::workstation(),
            "more than 64 processors, and all of them are busy",
        )
        .from(5, render.takes_processor(0.96))
        .ends_with(V::CpuNamed),
    ]
}

pub(super) fn disks() -> Vec<Scenario> {
    let slow = || Pc::laptop().with_hard_disk();
    let backup = app("Saltmarsh Backup");
    let explorer = windows_part("explorer.exe");
    vec![
        // Each piece of 1 MB waits for a long time, and still the disk does what it can.
        Scenario::on(slow(), "large files are copied on a hard disk")
            .from(5, explorer.reads_and_writes('C', 26.0, 26.0))
            .from(5, disk('C').is_busy(1.0, 200.0))
            .ends_with(V::DiskBusyNamed),
        Scenario::on(slow(), "a backup of everything on a hard disk")
            .from(5, backup.reads_and_writes('C', 34.0, 12.0))
            .from(5, disk('C').is_busy(0.99, 44.0))
            .ends_with(V::DiskBusyNamed),
        Scenario::on(Pc::old(), "Windows looks through all files on a hard disk")
            .from(5, service("WSearch").reads_and_writes('C', 9.0, 3.0))
            .from(5, disk('C').is_busy(0.98, 38.0))
            .ends_with(V::DiskBusyNamed),
        Scenario::on(
            slow(),
            "a busy hard disk, and nobody knows what a process moves on a disk",
        )
        .from(5, backup.reads_and_writes('C', 34.0, 12.0))
        .from(5, disk('C').is_busy(0.99, 44.0))
        .always(pc().hides(SignalId::ProcDisk))
        .always(pc().hides(SignalId::ProcNet))
        .ends_with(V::DiskBusyLikely),
        Scenario::on(Pc::laptop(), "Windows itself keeps an SSD busy")
            .from(5, windows_part("System").reads_and_writes('C', 8.0, 21.0))
            .from(5, disk('C').is_busy(0.97, 40.0))
            .ends_with(V::DiskBusy),
        Scenario::on(
            Pc::laptop(),
            "a busy SSD, and nobody knows which drive lies on it",
        )
        .from(5, app("Harbor Sync").reads_and_writes('C', 12.0, 30.0))
        .from(5, disk('C').is_busy(0.97, 40.0))
        .always(pc().hides(SignalId::VolMap))
        .ends_with(V::DiskBusyNamed),
        Scenario::on(
            Pc::laptop().with_usb_stick('E'),
            "files are copied to a slow memory stick",
        )
        .from(5, app("Harbor Sync").writes('E', 14.0))
        .from(5, disk('E').is_busy(0.99, 200.0))
        .and_also(V::DiskBusyOther),
        Scenario::on(slow(), "a disk that gets nothing done")
            .from(5, disk('C').is_stuck())
            .ends_with(V::DiskSilent),
        Scenario::on(slow(), "a disk that needs five seconds for everything")
            .from(5, disk('C').does_one_transfer_in(5))
            .ends_with(V::DiskSlow),
    ]
}

pub(super) fn slowed_down() -> Vec<Scenario> {
    let call = app("Brackenlight Meetings");
    vec![
        Scenario::on(Pc::laptop(), "a hot laptop that works")
            .from(5, call.takes_processor(0.6))
            .from(5, pc().is_slowed_by_heat(0.58))
            .lasts(90)
            .ends_with(V::ThrottleHeat),
        Scenario::on(Pc::laptop(), "a charger that is too weak")
            .from(5, call.takes_processor(0.6))
            .from(5, pc().is_slowed_by_power(0.45))
            .lasts(90)
            .ends_with(V::ThrottlePower),
        Scenario::on(
            Pc::laptop().on_battery(0.17),
            "battery saver while the laptop works",
        )
        .always(pc().saves_battery())
        .from(5, call.takes_processor(0.6))
        .lasts(120)
        .ends_with(V::ThrottleSaver),
    ]
}

pub(super) fn update() -> Vec<Scenario> {
    let worker = windows_part("TiWorker.exe");
    let slow = || Pc::laptop().with_hard_disk();
    vec![
        Scenario::on(Pc::laptop(), "Windows installs an update")
            .at(4, update_begins(1))
            .from(6, worker.takes_processor(0.42))
            .ends_with(V::UpdateInstalling),
        Scenario::on(slow(), "Windows installs an update on a hard disk")
            .at(4, update_begins(1))
            .from(6, worker.takes_processor(0.06))
            .from(6, worker.reads_and_writes('C', 12.0, 19.0))
            .from(6, disk('C').is_busy(0.97, 34.0))
            .ends_with(V::UpdateInstallingDisk),
        Scenario::on(Pc::laptop(), "Windows tidies up after an update")
            .from(6, worker.takes_processor(0.42))
            .ends_with(V::UpdateMaintenance),
        Scenario::on(slow(), "Windows tidies up on a hard disk")
            .from(6, worker.takes_processor(0.06))
            .from(6, worker.reads_and_writes('C', 16.0, 9.0))
            .from(6, disk('C').is_busy(0.97, 34.0))
            .ends_with(V::UpdateMaintenanceDisk),
        // With little memory one process hosts many services, so nobody can say which one works.
        Scenario::on(
            Pc::virtual_machine(),
            "an update in a process with many other services",
        )
        .at(4, update_begins(1))
        .from(6, service("wuauserv").takes_processor(0.7))
        .ends_with(V::UpdateRunning),
        Scenario::on(Pc::laptop(), "Windows waits for a restart")
            .always(pc().waits_for_a_restart())
            .and_also(V::UpdateRestart),
    ]
}

pub(super) fn antivirus() -> Vec<Scenario> {
    let defender = service("WinDefend");
    vec![
        Scenario::on(Pc::laptop(), "a full scan")
            .at(4, scan_begins(1))
            .from(5, defender.takes_processor(0.46))
            .from(5, defender.reads('C', 160.0))
            .ends_with(V::AvScan),
        Scenario::on(Pc::desktop(), "a quick scan")
            .at(4, scan_begins(1))
            .during(5..55, defender.takes_processor(0.4))
            .at(55, scan_ends(1))
            .lasts(50)
            .ends_with(V::AvScan),
        Scenario::on(Pc::laptop().with_hard_disk(), "a scan of a hard disk")
            .at(4, scan_begins(1))
            .from(5, defender.takes_processor(0.05))
            .from(5, defender.reads('C', 38.0))
            .from(5, disk('C').is_busy(0.96, 31.0))
            .ends_with(V::AvScanDisk),
        Scenario::on(
            Pc::laptop(),
            "a scan, and nobody knows which process hosts a service",
        )
        .at(4, scan_begins(1))
        .from(5, defender.takes_processor(0.7))
        .always(pc().hides(SignalId::SvcPids))
        .ends_with(V::AvScanPlain),
        Scenario::on(
            Pc::laptop(),
            "the antivirus looks at everything that a program does",
        )
        .from(5, defender.takes_processor(0.44))
        .ends_with(V::AvBusy),
    ]
}

pub(super) fn growth() -> Vec<Scenario> {
    let chat = app("Fernwhistle Chat");
    let small = || Pc::laptop().with_memory(8);
    vec![
        Scenario::on(
            Pc::laptop(),
            "an app that has been growing for an hour and a half",
        )
        .always(chat.grows_by_mib(120))
        .lasts(5700)
        .and_also(V::MemGrowingMinutes),
        Scenario::on(
            small(),
            "an app that has been growing for more than two hours",
        )
        .always(chat.grows_by_mib(120))
        .lasts(9000)
        .ends_with(V::MemGrowingHours),
        Scenario::on(small(), "an app that grows in steps")
            .always(chat.grows_in_jumps_of_mib(120))
            .lasts(9000)
            .ends_with(V::MemGrowingHours),
        Scenario::on(
            Pc::desktop().with_memory(64),
            "an app that grows on a PC with a lot of memory",
        )
        .always(chat.grows_by_mib(120))
        .lasts(6600)
        .and_also(V::MemGrowingMinutes),
    ]
}

pub(super) fn graphics() -> Vec<Scenario> {
    let game = app("Marshlight Racers");
    let paint = app("Marrowstone Paint");
    vec![
        Scenario::on(
            Pc::desktop(),
            "an app uses the whole graphics card, and nobody sees it",
        )
        .from(5, app("Lanternfish Video").takes_graphics(1.0))
        .ends_with(V::GpuBusy),
        Scenario::on(Pc::desktop(), "two apps share the graphics card")
            .from(5, app("Lanternfish Video").takes_graphics(0.52))
            .from(5, paint.takes_graphics(0.5))
            .and_also(V::GpuBusyGeneric),
        Scenario::on(Pc::desktop(), "a game that uses all of the graphics card")
            .from(2, game.runs())
            .from(2, game.is_in_front())
            .from(6, game.takes_graphics(1.0))
            .from(6, game.takes_processor(0.3))
            .and_also(V::GpuOwn),
        Scenario::on(Pc::desktop(), "a picture that fills the graphics memory")
            .from(5, paint.fills_graphics_memory_up_to_mib(210))
            .ends_with(V::GpuMemory),
    ]
}

pub(super) fn startup() -> Vec<Scenario> {
    vec![
        Scenario::on(
            Pc::laptop().with_hard_disk().started_before(46, 8),
            "many apps start after the sign-in on a hard disk",
        )
        .lasts(30)
        .ends_with(V::StartupBusy),
    ]
}

pub(super) fn space() -> Vec<Scenario> {
    let left = |mib: u64| Pc::laptop().with_drive('C', 243_000, mib);
    vec![
        Scenario::on(left(940), "a full drive").ends_with(V::SpaceCritical),
        Scenario::on(left(4_100), "a drive with 4 GB left").and_also(V::SpaceLow),
        Scenario::on(left(4_100), "a drive with 4 GB left for half an hour")
            .lasts(1800)
            .and_also(V::SpaceLow),
    ]
}

pub(super) fn network() -> Vec<Scenario> {
    const MBIT: u64 = 1_000_000;
    let line = || Pc::laptop().with_link(100 * MBIT, 100 * MBIT);
    let launcher = app("Pixelwharf Launcher");
    vec![
        Scenario::on(
            line().without_service(),
            "a full connection, and nobody knows whose",
        )
        .from(5, launcher.downloads(0.9))
        .ends_with(V::NetFull),
        Scenario::on(line(), "a game is downloaded")
            .from(5, launcher.downloads(0.9))
            .ends_with(V::NetFullNamed),
        Scenario::on(
            Pc::desktop().with_link(1000 * MBIT, 20 * MBIT),
            "photos are sent over a connection that sends slowly",
        )
        .from(5, app("Harbor Sync").uploads(0.92))
        .ends_with(V::NetFullNamed),
        Scenario::on(
            Pc::laptop(),
            "a connection that loses much of what it sends",
        )
        .from(5, pc().sends_again(0.09))
        .ends_with(V::NetLoss),
        Scenario::on(Pc::desktop(), "somebody pulls the cable")
            .from(20, pc().is_offline())
            .ends_with(V::NetOffline),
    ]
}

pub(super) fn windows() -> Vec<Scenario> {
    let writer = app("Quillbrook Writer");
    vec![
        Scenario::on(Pc::laptop(), "the app in front no longer answers")
            .always(writer.is_in_front())
            .from(15, writer.hangs())
            .ends_with(V::HungNamed),
        Scenario::on(Pc::laptop(), "three apps no longer answer")
            .from(15, writer.hangs())
            .from(16, app("Tidewater Mail").hangs())
            .from(18, app("Foldaway PDF").hangs())
            .ends_with(V::HungMany),
    ]
}
