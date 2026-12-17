//! Several things at once. One of them explains the others, or is worse than they are.

use crate::{
    rules::VariantId as V,
    sim::{Pc, Scenario, app, disk, pc, scan_begins, service, update_begins, windows_part},
};

pub(super) fn scenarios() -> Vec<Scenario> {
    let mut all = one_explains_the_other();
    all.extend(one_is_worse());
    all.extend(the_clock_and_sleep());
    all
}

fn one_explains_the_other() -> Vec<Scenario> {
    let slow = || Pc::laptop().with_hard_disk();
    let worker = windows_part("TiWorker.exe");
    let defender = service("WinDefend");
    vec![
        Scenario::on(slow(), "an update makes the disk busy")
            .at(4, update_begins(1))
            .from(6, worker.takes_processor(0.22))
            .from(6, worker.reads_and_writes('C', 14.0, 22.0))
            .from(6, disk('C').is_busy(0.99, 41.0))
            .ends_with(V::UpdateInstallingDisk),
        Scenario::on(Pc::laptop(), "a scan makes the processor busy")
            .at(4, scan_begins(1))
            .from(5, defender.takes_processor(0.9))
            .ends_with(V::AvScan),
        Scenario::on(
            slow().with_memory(8),
            "too little memory makes the disk busy",
        )
        .from(5, app("Northwind Browser").fills_memory_up_to_mib(300))
        .from(5, pc().pages(460.0))
        .from(5, disk('C').is_busy(0.98, 42.0))
        .ends_with(V::MemLowNamed),
        Scenario::on(
            Pc::desktop()
                .with_hard_disk()
                .with_processors(24)
                .started_before(60, 10),
            "many apps start, and one of them takes most of the processor",
        )
        .from(1, app("Lanternfish Video").takes_processor(0.62))
        .lasts(34)
        .ends_with(V::CpuNamed)
        .and_also(V::StartupBusy),
        Scenario::on(
            slow().started_before(70, 12),
            "an update goes on after the restart",
        )
        .at(3, update_begins(1))
        .from(4, worker.takes_processor(0.5))
        .from(4, worker.reads_and_writes('C', 10.0, 18.0))
        .lasts(60)
        .ends_with(V::UpdateInstallingDisk),
        Scenario::on(
            Pc::virtual_machine(),
            "Windows 10 in a small virtual machine installs an update",
        )
        .at(4, update_begins(1))
        .from(6, worker.takes_processor(0.6))
        .ends_with(V::UpdateInstalling),
    ]
}

fn one_is_worse() -> Vec<Scenario> {
    const MBIT: u64 = 1_000_000;
    let writer = app("Quillbrook Writer");
    let render = app("Lanternfish Video");
    let backup = app("Saltmarsh Backup");
    let chat = app("Fernwhistle Chat");
    vec![
        Scenario::on(
            Pc::laptop().with_hard_disk(),
            "a busy disk, and an app in the background no longer answers",
        )
        .always(app("Northwind Browser").is_in_front())
        .from(5, backup.reads_and_writes('C', 34.0, 12.0))
        .from(5, disk('C').is_busy(0.99, 60.0))
        .from(12, writer.hangs())
        .ends_with(V::DiskBusyNamed)
        .and_also(V::HungNamed),
        Scenario::on(
            Pc::desktop(),
            "a busy processor, and the app in front no longer answers",
        )
        .always(writer.is_in_front())
        .from(5, render.takes_processor(0.99))
        .from(12, writer.hangs())
        .ends_with(V::HungNamed)
        .and_also(V::CpuNamed),
        Scenario::on(
            Pc::laptop(),
            "a somewhat slow SSD, and the app in front no longer answers",
        )
        .always(writer.is_in_front())
        .from(5, backup.reads_and_writes('C', 20.0, 16.0))
        .from(5, disk('C').is_busy(0.96, 20.0))
        .from(12, writer.hangs())
        .ends_with(V::HungNamed)
        .and_also(V::DiskBusyNamed),
        Scenario::on(
            Pc::laptop(),
            "the app in front waits for a very slow SSD and no longer answers",
        )
        .always(writer.is_in_front())
        .from(5, writer.reads_and_writes('C', 11.0, 21.0))
        .from(5, disk('C').is_busy(0.97, 40.0))
        .from(12, writer.hangs())
        .ends_with(V::DiskBusyNamed)
        .and_also(V::HungNamed),
        // After a minute nobody asks any more who it is. The sentence stays, without the name.
        Scenario::on(
            Pc::desktop(),
            "the graphics card works for ten minutes without a window",
        )
        .from(5, render.takes_graphics(1.0))
        .lasts(600)
        .ends_with(V::GpuBusyGeneric),
        Scenario::on(
            Pc::laptop().with_page_file(512),
            "an app grows for hours, and nearly all memory is promised",
        )
        .always(app("Northwind Browser").holds_mib(5200))
        .always(chat.grows_by_mib(180))
        .lasts(9000)
        .ends_with(V::MemCommit)
        .and_also(V::MemGrowingHours),
        // What programs on the same PC tell each other does not go through the cable.
        Scenario::on(
            Pc::desktop().with_link(100 * MBIT, 100 * MBIT),
            "a full connection, and a database that talks to its own PC",
        )
        .from(5, app("Bluethistle Database").talks_to_this_pc(1024.0))
        .from(5, app("Pixelwharf Launcher").downloads(0.9))
        .ends_with(V::NetFull),
        Scenario::on(Pc::laptop(), "one busy thread on every processor")
            .from(5, render.takes_processor(1.0))
            .ends_with(V::CpuNamed),
    ]
}

fn the_clock_and_sleep() -> Vec<Scenario> {
    let render = app("Lanternfish Video");
    let worker = windows_part("TiWorker.exe");
    let defender = service("WinDefend");
    vec![
        Scenario::on(Pc::laptop(), "the PC sleeps in the middle of hard work")
            .from(5, render.takes_processor(0.95))
            .during(60..1800, pc().sleeps())
            .lasts(1860)
            .ends_with(V::CpuNamed),
        Scenario::on(Pc::laptop(), "the clock is set back by an hour")
            .from(5, render.takes_processor(0.95))
            .from(30, pc().has_its_clock_moved(-3600))
            .lasts(90)
            .ends_with(V::CpuNamed),
        Scenario::on(Pc::laptop(), "the clock is set back during an update")
            .at(4, update_begins(1))
            .from(6, worker.takes_processor(0.42))
            .from(30, pc().has_its_clock_moved(-3600))
            .lasts(90)
            .ends_with(V::UpdateInstalling),
        Scenario::on(Pc::laptop(), "the clock is set back during a scan")
            .at(4, scan_begins(1))
            .from(5, defender.takes_processor(0.46))
            .from(30, pc().has_its_clock_moved(-3600))
            .lasts(90)
            .ends_with(V::AvScan),
    ]
}
