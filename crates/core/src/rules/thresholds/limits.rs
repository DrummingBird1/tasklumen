//! The values themselves.
//!
//! `_exit` is the looser limit at which a rule lets go again. `_worst` is where the severity stops
//! rising. Shares are from 0 to 1, severities from 0 to 100.

use crate::{model::Media, rules::Hold};
use serde::{Deserialize, Serialize};

pub(in crate::rules) const MB: f64 = 1_048_576.;
pub(in crate::rules) const GB: f64 = 1024. * MB;

const fn hold(enter_cov: f32, enter_window_s: u16, exit_cov: f32, exit_window_s: u16) -> Hold {
    Hold {
        enter_cov,
        enter_window_s,
        exit_cov,
        exit_window_s,
    }
}

macro_rules! limits {
    ($($(#[$doc:meta])* $group:ident {
        $($(#[$note:meta])* $name:ident: $kind:ty = $value:expr,)*
    })*) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
            pub(in crate::rules) struct $group {
                $($(#[$note])* pub(in crate::rules) $name: $kind,)*
            }

            impl Default for $group {
                fn default() -> Self {
                    Self { $($name: $value,)* }
                }
            }
        )*
    };
}

limits! {
    /// Inside these limits the PC is fine.
    Calm {
        load: f64 = 0.60,
        /// Of these three, one is enough.
        available_share: f64 = 0.15,
        available_gb: f64 = 4.,
        paging: f64 = 0.03,
        disk_active: f64 = 0.70,
        /// As a part of the latency limit of that disk.
        latency_part: f64 = 0.5,
    }

    /// When which state is shown.
    States {
        calm_s: u16 = 10,
        calm_part: f32 = 0.90,
        /// "Checking" lasts at most this long.
        busy_s: u16 = 20,
        busy_part: f32 = 0.75,
        blind_s: u16 = 20,
        /// How long a state stays after its reason has gone.
        stay_s: u16 = 20,
        /// A headline whose end limits were met for this long is marked as over, and after this
        /// much more it is over.
        ended_s: u16 = 5,
        over_s: u16 = 60,
        /// "It still feels slow" counts for this long.
        slow_s: u16 = 300,
    }

    /// The evidence that an app needs before it is named.
    Names {
        share: f64 = 0.50,
        /// How many times as much as the next app.
        ratio: f64 = 1.5,
        /// For which part of the enter window it has to lead.
        window_part: f32 = 0.60,
        /// For another app, or none, to lead this long ends a name.
        other_s: u16 = 5,
        /// Of the installed memory.
        memory_share: f64 = 0.25,
        /// The processor time of all apps together, against that of the PC. More does not fit.
        sum_max: f64 = 1.10,
        /// Without the bytes per disk: the part of everything that is read and written.
        likely_share: f64 = 0.60,
        /// The sum over the apps, against what the device really moved.
        fit_low: f64 = 0.5,
        fit_high: f64 = 1.5,
        /// The part of all bytes that has to go to this disk. Windows does not split them.
        one_disk: f64 = 0.80,
    }

    /// Scores and places.
    Rank {
        headline: f64 = 30.,
        also: f64 = 15.,
        /// How much higher another finding has to be, and for how long.
        margin: f64 = 10.,
        rival_s: u16 = 3,
        /// A headline stays at least this long.
        shown_s: u16 = 10,
        focus: f64 = 1.2,
        elsewhere: f64 = 0.6,
        high: f64 = 0.80,
        /// The processor and the disk are never called certain before this time.
        sure_s: u16 = 60,
        numbers_s: u16 = 2,
        /// The numbers of the moment are the means of this time, so that one reading alone changes
        /// little.
        moment_s: u16 = 5,
        /// A cause takes in a symptom if it makes this part of the load.
        takes_load: f64 = 0.50,
        /// The same for memory and the reads of its disk.
        takes_reads: f64 = 0.40,
    }

    /// Low memory.
    Memory {
        /// Memory that is moved to the disk and back, while less than this is left.
        low_share: f64 = 0.10,
        low_gb: f64 = 4.,
        low_share_exit: f64 = 0.15,
        low_gb_exit: f64 = 6.,
        low_share_worst: f64 = 0.01,
        paging: f64 = 0.10,
        paging_exit: f64 = 0.03,
        paging_worst: f64 = 0.40,
        /// So little that nothing else has to be true.
        empty_share: f64 = 0.01,
        empty_mb: f64 = 500.,
        /// On a small PC 500 MB are normal.
        empty_share_max: f64 = 0.10,
        empty_share_exit: f64 = 0.02,
        empty_mb_exit: f64 = 1024.,
        empty_share_max_exit: f64 = 0.15,
        /// Of everything that Windows can promise to programs, also in the page file.
        commit: f64 = 0.90,
        commit_exit: f64 = 0.85,
        commit_worst: f64 = 0.98,
        /// How long a warning of Windows about it counts.
        commit_event_s: u16 = 300,
        severity: f64 = 40.,
        severity_more: f64 = 60.,
        confidence: f64 = 0.90,
        /// From here on it is worth saying how often Windows reads memory back from the disk.
        page_reads: f64 = 10.,
        hold: Hold = hold(0.70, 20, 0.80, 30),
    }

    /// A busy processor.
    Processor {
        load: f64 = 0.85,
        load_exit: f64 = 0.70,
        severity: f64 = 40.,
        severity_more: f64 = 40.,
        /// The apps that are counted make this part of the load.
        many_share: f64 = 0.80,
        interrupts: f64 = 0.15,
        interrupts_exit: f64 = 0.08,
        /// Of one logical processor. Windows often gives the interrupts of a device to a single one.
        interrupts_lp: f64 = 0.80,
        interrupts_lp_exit: f64 = 0.60,
        driver_severity: f64 = 55.,
        /// One thread, as a share of one logical processor.
        thread: f64 = 0.90,
        thread_exit: f64 = 0.75,
        thread_severity: f64 = 25.,
        confidence: f64 = 0.95,
        hold: Hold = hold(0.75, 20, 0.80, 15),
    }

    /// A busy or slow disk.
    Disk {
        active: f64 = 0.90,
        active_exit: f64 = 0.70,
        /// Also for a disk of unknown type.
        hdd_latency_ms: f64 = 25.,
        ssd_latency_ms: f64 = 10.,
        latency_part_exit: f64 = 0.5,
        /// As a multiple of the limit.
        latency_worst: f64 = 4.,
        severity: f64 = 45.,
        severity_more: f64 = 45.,
        /// For a disk that Windows does not need.
        other_part: f64 = 0.5,
        slow_ms: f64 = 100.,
        slow_ms_exit: f64 = 50.,
        slow_active: f64 = 0.50,
        slow_active_exit: f64 = 0.30,
        /// Transfers per second.
        slow_ops: f64 = 50.,
        slow_ops_exit: f64 = 100.,
        /// A healthy hard disk that copies large files also has few and long transfers.
        slow_mb: f64 = 10.,
        slow_mb_exit: f64 = 20.,
        slow_severity: f64 = 90.,
        /// So long without a finished request, and nothing can be said about the time of one.
        silent_s: u16 = 10,
        /// The same after one has just finished.
        silent_again_s: u16 = 30,
        confidence: f64 = 0.90,
        confidence_unknown: f64 = 0.80,
        hold: Hold = hold(0.75, 20, 0.80, 20),
        slow_hold: Hold = hold(0.75, 30, 0.80, 20),
    }

    /// A processor that is held back.
    Throttle {
        /// The speed that is allowed, as a share of the normal one.
        limit: f64 = 0.80,
        limit_exit: f64 = 0.90,
        limit_worst: f64 = 0.40,
        /// A low speed without work is normal.
        cpu: f64 = 0.50,
        cpu_exit: f64 = 0.40,
        severity: f64 = 40.,
        severity_more: f64 = 50.,
        confidence: f64 = 0.85,
        saver_severity: f64 = 35.,
        saver_confidence: f64 = 0.95,
        hold: Hold = hold(0.75, 40, 0.80, 40),
    }

    /// A part of Windows that works so much that the user notices it.
    Work {
        cpu: f64 = 0.15,
        cpu_exit: f64 = 0.10,
        cpu_worst: f64 = 0.60,
        /// Of everything that is read and written. It counts only while the disk is busy.
        io: f64 = 0.30,
        io_exit: f64 = 0.20,
        io_worst: f64 = 0.80,
        disk: f64 = 0.70,
        disk_exit: f64 = 0.50,
        /// The sentence changes between processor and disk only if the other one is this much
        /// worse. From 0 to 1, where 1 is the worst.
        other: f64 = 0.10,
    }

    /// Windows Update.
    Update {
        work: Work = Work::default(),
        severity: f64 = 40.,
        severity_more: f64 = 35.,
        running_severity: f64 = 50.,
        restart_severity: f64 = 20.,
        installing: f64 = 0.85,
        installing_likely: f64 = 0.75,
        maintenance: f64 = 0.65,
        maintenance_likely: f64 = 0.60,
        running: f64 = 0.65,
        restart: f64 = 0.95,
        /// An update that began and never ended is forgotten after this time.
        open_h: f64 = 2.,
        hold: Hold = hold(0.50, 30, 0.90, 60),
    }

    /// Windows Security.
    Antivirus {
        work: Work = Work { cpu: 0.10, cpu_exit: 0.05, ..Work::default() },
        /// Without a scan.
        busy_cpu: f64 = 0.15,
        busy_cpu_exit: f64 = 0.10,
        severity: f64 = 40.,
        severity_more: f64 = 35.,
        plain_severity: f64 = 50.,
        confidence: f64 = 0.95,
        busy_confidence: f64 = 0.85,
        plain_confidence: f64 = 0.65,
        open_h: f64 = 4.,
        hold: Hold = hold(0.50, 30, 0.90, 60),
    }

    /// Memory that only grows.
    Growth {
        /// Smaller processes are not followed.
        process_mb: f64 = 200.,
        /// The least growth, as a share of the installed memory, between two fixed sizes.
        share: f64 = 0.05,
        least_mb: f64 = 500.,
        most_mb: f64 = 1024.,
        /// The same for one hour.
        hour_share: f64 = 0.01,
        hour_least_mb: f64 = 100.,
        hour_most_mb: f64 = 300.,
        /// The end against the beginning.
        ratio: f64 = 1.5,
        /// Growth by this many times the least growth needs no ratio. A process that was large
        /// before anybody looked would otherwise never be found.
        large: f64 = 2.,
        rising: f64 = 0.80,
        jump: f64 = 0.60,
        /// It ends when it gives back more than this part of the growth.
        drop: f64 = 0.20,
        /// And when the last half hour brought less than this part of it.
        still: f64 = 0.01,
        severity: f64 = 30.,
        severity_more: f64 = 20.,
        worst_from: f64 = 0.05,
        worst_to: f64 = 0.25,
        confidence: f64 = 0.75,
    }

    /// A graphics card.
    Graphics {
        load: f64 = 0.95,
        load_exit: f64 = 0.80,
        severity: f64 = 40.,
        severity_more: f64 = 15.,
        /// The app that the user works with may use all of it.
        own_severity: f64 = 20.,
        memory: f64 = 0.95,
        memory_exit: f64 = 0.90,
        /// Cards with less memory of their own use that of the PC.
        memory_least_gb: f64 = 1.,
        memory_severity: f64 = 55.,
        confidence: f64 = 0.85,
        hold: Hold = hold(0.70, 30, 0.80, 20),
    }

    /// The time after signing in.
    Startup {
        begins_s: u16 = 300,
        ends_s: u16 = 600,
        load: f64 = 0.70,
        load_exit: f64 = 0.60,
        disk: f64 = 0.80,
        disk_exit: f64 = 0.70,
        /// As a part of the latency limit of the disk.
        latency_part: f64 = 0.5,
        apps: u16 = 3,
        /// An app with less than this is not counted.
        app_share: f64 = 0.01,
        new_share: f64 = 0.50,
        new_share_exit: f64 = 0.30,
        severity: f64 = 55.,
        /// So much less after `begins_s`.
        severity_less: f64 = 19.,
        confidence: f64 = 0.85,
        hold: Hold = hold(0.60, 15, 0.80, 20),
    }

    /// A drive without room.
    Space {
        /// The larger one of two limits counts, one for small drives and one for large ones.
        small_gb: f64 = 5.,
        small_share: f64 = 0.10,
        large_gb: f64 = 20.,
        large_share: f64 = 0.03,
        exit_factor: f64 = 1.25,
        low_severity: f64 = 20.,
        full_gb: f64 = 1.,
        full_gb_exit: f64 = 1.25,
        full_severity: f64 = 60.,
        fullest_mb: f64 = 500.,
        fullest_severity: f64 = 80.,
        confidence: f64 = 1.,
    }

    /// The network.
    Network {
        /// Of the speed of the link in this direction.
        link: f64 = 0.80,
        link_exit: f64 = 0.65,
        full_severity: f64 = 55.,
        full_confidence: f64 = 0.65,
        named_confidence: f64 = 0.85,
        /// Data that had to be sent again.
        loss: f64 = 0.05,
        loss_exit: f64 = 0.03,
        loss_worst: f64 = 0.15,
        /// With fewer segments the share says nothing.
        segments: f64 = 500.,
        loss_severity: f64 = 50.,
        loss_severity_more: f64 = 30.,
        loss_confidence: f64 = 0.65,
        offline_severity: f64 = 45.,
        offline_confidence: f64 = 0.90,
        hold: Hold = hold(0.75, 30, 0.80, 30),
        offline_hold: Hold = hold(1., 10, 1., 3),
    }

    /// An app that does not respond.
    Hung {
        severity: f64 = 70.,
        focus_severity: f64 = 85.,
        minimized_severity: f64 = 45.,
        confidence: f64 = 0.95,
        hold: Hold = hold(1., 5, 1., 3),
    }
}

impl Memory {
    /// Below this the PC is short of memory, if it also has to move some of it to the disk.
    pub(in crate::rules) fn low(&self, installed: f64) -> f64 {
        (self.low_share * installed).min(self.low_gb * GB)
    }

    pub(in crate::rules) fn low_exit(&self, installed: f64) -> f64 {
        (self.low_share_exit * installed).min(self.low_gb_exit * GB)
    }

    /// Below this nothing else has to be true.
    pub(in crate::rules) fn empty(&self, installed: f64) -> f64 {
        let small = (self.empty_mb * MB).min(self.empty_share_max * installed);
        small.max(self.empty_share * installed)
    }

    pub(in crate::rules) fn empty_exit(&self, installed: f64) -> f64 {
        let small = (self.empty_mb_exit * MB).min(self.empty_share_max_exit * installed);
        small.max(self.empty_share_exit * installed)
    }

    /// What the reason and the line in the chart call low. On a large PC almost nothing left is
    /// more than 4 GB.
    pub(in crate::rules) fn line(&self, installed: f64) -> f64 {
        self.low(installed).max(self.empty(installed))
    }
}

impl Disk {
    /// The latency in milliseconds from which a disk of this type is too slow.
    pub(in crate::rules) fn latency(&self, media: Media) -> f64 {
        match media {
            Media::Ssd => self.ssd_latency_ms,
            Media::Hdd | Media::Unknown => self.hdd_latency_ms,
        }
    }
}

impl Space {
    /// How much should be free on a drive of this size.
    pub(in crate::rules) fn floor(&self, size: f64) -> f64 {
        let small = (self.small_gb * GB).min(self.small_share * size);
        let large = (self.large_gb * GB).min(self.large_share * size);
        small.max(large)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(value: f64, expected: f64) -> bool {
        (value - expected).abs() < 0.5
    }

    #[test]
    fn low_memory_depends_on_how_much_there_is() {
        let limits = Memory::default();
        for (gb, low, low_exit, empty, empty_exit) in [
            (4., 410., 614., 410., 614.),
            (8., 819., 1229., 500., 1024.),
            (16., 1638., 2458., 500., 1024.),
            (32., 3277., 4915., 500., 1024.),
            (64., 4096., 6144., 655., 1311.),
            (128., 4096., 6144., 1311., 2621.),
        ] {
            let installed = gb * GB;
            assert!(close(limits.low(installed) / MB, low), "{gb} GB");
            assert!(close(limits.low_exit(installed) / MB, low_exit), "{gb} GB");
            assert!(close(limits.empty(installed) / MB, empty), "{gb} GB");
            assert!(
                close(limits.empty_exit(installed) / MB, empty_exit),
                "{gb} GB"
            );
        }
    }

    #[test]
    fn a_small_drive_needs_a_larger_share_free() {
        let limits = Space::default();
        for (size, floor) in [
            (32., 3.2),
            (64., 5.),
            (128., 5.),
            (256., 7.68),
            (512., 15.36),
            (1024., 20.),
            (4096., 20.),
        ] {
            assert!(
                (limits.floor(size * GB) / GB - floor).abs() < 0.01,
                "{size} GB"
            );
        }
    }
}
