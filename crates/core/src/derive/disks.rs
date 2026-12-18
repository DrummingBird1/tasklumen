//! Disks, and the drives on them.

use super::{
    NOT_YET,
    counters::{Before, rates, share_left, temperature},
    held::{Held, Moment, Shared},
};
use crate::model::{
    DeciC, DiskId, DiskRoles, DiskSample, Media, Mono, Ratio, Row, Sec, Sig, Timed, VolumeSample,
    Why,
    raw::{RawDisk, RawDiskCounters, RawSpace, RawTick, RawVolume, Reading},
};
use std::collections::BTreeMap;

#[derive(Debug)]
pub(super) struct Disks {
    list: Held<Vec<RawDisk>>,
    disks: BTreeMap<DiskId, Disk>,
    temps: Held<Vec<(DiskId, Sig<DeciC>)>>,
    volumes: Held<Vec<RawVolume>>,
    space: Held<Vec<RawSpace>>,
    disk_samples: Shared<Vec<DiskSample>>,
    volume_samples: Shared<Vec<VolumeSample>>,
}

impl Disks {
    pub(super) fn new() -> Self {
        Self {
            list: Held::new(Row::Once),
            disks: BTreeMap::new(),
            temps: Held::new(Row::DiskTemp),
            volumes: Held::new(Row::Once),
            space: Held::new(Row::Space),
            disk_samples: Shared::default(),
            volume_samples: Shared::default(),
        }
    }

    pub(super) fn slept(&mut self) {
        for disk in self.disks.values_mut() {
            disk.before.forget();
            disk.waits = 0;
        }
    }

    pub(super) fn take(&mut self, raw: &RawTick) {
        self.list.keep_new(&raw.disk_list);
        self.temps.keep_new(&raw.disk_temps);
        self.volumes.keep_new(&raw.volumes);
        self.space.keep_new(&raw.space);
        for (id, reading) in &raw.disks {
            self.disks.entry(*id).or_default().take(reading);
        }
        // A reading can come in after its disk was unplugged.
        if let Some(Ok(list)) = self.list.last() {
            self.disks
                .retain(|id, _| list.iter().any(|disk| disk.id == *id));
        }
    }

    /// `focus` is the letter of the drive from which the app in front was started.
    pub(super) fn disks(
        &mut self,
        moment: Moment<'_>,
        focus: Option<char>,
    ) -> Sec<Vec<DiskSample>> {
        let list = match self.list.current(moment) {
            Sig::Value(list) => {
                let mut list = list.clone();
                list.sort_by_key(|disk| disk.id);
                Sig::Value(list)
            }
            Sig::Unavailable(why) if self.disks.is_empty() => Sig::Unavailable(why),
            // They work, also if nobody can say what they are.
            Sig::Unavailable(_) => Sig::Value(self.disks.keys().map(|id| unknown(*id)).collect()),
        };
        let volumes = self.volumes.current(moment);
        let roles = volumes.and_then(|volumes| roles(volumes, focus));
        let samples = list.map(|list| {
            let sample = |disk: &RawDisk| {
                let roles = roles.as_ref();
                let roles = roles.map(|roles| roles.get(&disk.id).copied().unwrap_or_default());
                self.sample(moment, disk, roles)
            };
            list.iter().map(sample).collect()
        });
        let newest = self.disks.values().filter_map(|disk| disk.work.at()).max();
        let at = newest.or(self.list.at()).unwrap_or(moment.now);
        self.disk_samples.section(at, samples)
    }

    fn sample(&self, moment: Moment<'_>, disk: &RawDisk, roles: Sig<DiskRoles>) -> DiskSample {
        let (at, work) = match self.disks.get(&disk.id) {
            Some(state) => (state.work.at(), state.work.current(moment)),
            None => (None, Sig::Unavailable(NOT_YET)),
        };
        let at = at.or(self.list.at()).unwrap_or(moment.now);
        let rate = |place: usize| work.and_then(|work| work.rates.map(|rates| rates[place]));
        DiskSample {
            id: disk.id,
            at,
            media: disk.media,
            fixed: disk.fixed,
            roles,
            active: work.and_then(|work| work.active),
            latency: work.and_then(|work| work.latency),
            read: rate(0),
            write: rate(1),
            read_ops: rate(2),
            write_ops: rate(3),
            queue: work.map(|work| work.queue),
            temp: self.temp(moment, at, disk.id),
        }
    }

    fn temp(&self, moment: Moment<'_>, at: Mono, id: DiskId) -> Timed<DeciC> {
        self.temps.timed(moment, at, |temps| {
            let temp = temps.iter().find(|(disk, _)| *disk == id);
            temp.map_or(Sig::Unavailable(NOT_YET), |(_, temp)| *temp)
                .and_then(|temp| match temp {
                    // A disk that does not measure it says 0.
                    DeciC(0) => Sig::Unavailable(Why::NotSupported),
                    DeciC(tenths) => temperature(tenths.into()),
                })
        })
    }

    pub(super) fn volumes(&mut self, moment: Moment<'_>) -> Sec<Vec<VolumeSample>> {
        let space = self.space.current(moment);
        let sample = |volume: &RawVolume| {
            let [free, total] = space_on(volume, space);
            VolumeSample {
                letter: volume.letter,
                disk: match volume.disks[..] {
                    [disk] => Some(disk),
                    _ => None,
                },
                windows: volume.windows,
                pagefile: volume.pagefile,
                free,
                total,
            }
        };
        let samples = self.volumes.current(moment).map(|volumes| {
            let mut samples: Vec<_> = volumes.iter().map(sample).collect();
            samples.sort_by_key(|volume| volume.letter);
            samples
        });
        let at = self.volumes.at().max(self.space.at()).unwrap_or(moment.now);
        self.volume_samples.section(at, samples)
    }
}

/// Better one disk too many that the PC may need than one too few.
fn unknown(id: DiskId) -> RawDisk {
    RawDisk {
        id,
        media: Media::Unknown,
        fixed: true,
    }
}

/// Why each disk matters. Without the disk of Windows or of a page file nobody can say that another
/// one does not matter, so then all roles are missing.
fn roles(volumes: &[RawVolume], focus: Option<char>) -> Sig<BTreeMap<DiskId, DiskRoles>> {
    let mut needed = volumes
        .iter()
        .filter(|volume| volume.windows || volume.pagefile);
    if !volumes.iter().any(|volume| volume.windows) || needed.any(|volume| volume.disks.is_empty())
    {
        return Sig::Unavailable(Why::SourceFailed);
    }
    let mut roles: BTreeMap<DiskId, DiskRoles> = BTreeMap::new();
    for volume in volumes {
        for disk in &volume.disks {
            let roles = roles.entry(*disk).or_default();
            roles.windows |= volume.windows;
            roles.pagefile |= volume.pagefile;
            roles.focus |= focus.is_some_and(|focus| focus.eq_ignore_ascii_case(&volume.letter));
        }
    }
    Sig::Value(roles)
}

/// The bytes that are free, and all bytes.
fn space_on(volume: &RawVolume, space: Sig<&Vec<RawSpace>>) -> [Sig<u64>; 2] {
    if !volume.windows && !volume.pagefile {
        return [Sig::Unavailable(Why::NotSupported); 2];
    }
    let row = space.and_then(|space| {
        let row = space.iter().find(|row| row.letter == volume.letter);
        Sig::from_option(row, NOT_YET)
    });
    match row {
        Sig::Value(row) => {
            let is_possible = match (row.free, row.total) {
                (_, Sig::Value(0)) => false,
                (Sig::Value(free), Sig::Value(total)) => free <= total,
                _ => true,
            };
            if is_possible {
                [row.free, row.total]
            } else {
                [Sig::Unavailable(Why::SourceFailed); 2]
            }
        }
        Sig::Unavailable(why) => [Sig::Unavailable(why); 2],
    }
}

#[derive(Debug)]
struct Disk {
    before: Before<RawDiskCounters>,
    /// How long it has been busy without finishing anything, in ticks.
    waits: u64,
    work: Held<Work>,
}

impl Default for Disk {
    fn default() -> Self {
        Self {
            before: Before::default(),
            waits: 0,
            work: Held::new(Row::Fast),
        }
    }
}

/// What a disk did between two readings.
#[derive(Clone, Copy, Debug)]
struct Work {
    active: Sig<Ratio>,
    latency: Sig<f32>,
    /// Bytes read, bytes written, reads and writes.
    rates: Sig<[f32; 4]>,
    queue: u32,
}

impl Disk {
    fn take(&mut self, reading: &Reading<RawDiskCounters>) {
        let work = reading.data.map(|now| self.compare(reading.at, now));
        self.work.keep(reading.at, work);
    }

    fn compare(&mut self, at: Mono, now: RawDiskCounters) -> Work {
        let nothing = Work {
            active: Sig::Unavailable(NOT_YET),
            latency: Sig::Unavailable(NOT_YET),
            rates: Sig::Unavailable(NOT_YET),
            queue: now.queue,
        };
        // The clock of the driver stands still, so its counters are still those of the reading
        // before. The next ones are compared with that one.
        let before = self.before.get();
        if before.is_some_and(|before| before.query_time == now.query_time) {
            return nothing;
        }
        let Some((before, wall)) = self.before.replace(at, now) else {
            return nothing;
        };
        let Some(spent) = Spent::between(&now, &before) else {
            self.waits = 0;
            return nothing;
        };
        let busy = spent.clock.saturating_sub(spent.idle);
        let ticks = if spent.transfers > 0 {
            self.waits = 0;
            spent.working as f64 / spent.transfers as f64
        } else {
            // If it had nothing to do for a moment, nothing waits since before that.
            let since_before = if spent.idle > 0 { 0 } else { self.waits };
            self.waits = busy.saturating_add(since_before);
            self.waits as f64
        };
        let flow = |disk: &RawDiskCounters| {
            let (reads, writes) = (disk.read_ops.into(), disk.write_ops.into());
            [disk.bytes.read, disk.bytes.write, reads, writes]
        };
        Work {
            active: share_left(spent.clock, spent.idle, spent.clock),
            latency: Sig::Value((ticks / 1e4) as f32),
            rates: rates(flow(&now), flow(&before), wall),
            queue: now.queue,
        }
    }
}

/// Differences between two readings, in ticks.
struct Spent {
    clock: u64,
    idle: u64,
    /// Transfers that ran at once add up.
    working: u64,
    transfers: u64,
}

impl Spent {
    /// `None` if a counter went backwards: the disk started again, or it had more transfers than
    /// the counter can hold.
    fn between(now: &RawDiskCounters, before: &RawDiskCounters) -> Option<Self> {
        let grown =
            |counter: fn(&RawDiskCounters) -> u64| counter(now).checked_sub(counter(before));
        let working =
            grown(|disk| disk.read_time.0)?.saturating_add(grown(|disk| disk.write_time.0)?);
        Some(Self {
            clock: grown(|disk| disk.query_time.0)?,
            idle: grown(|disk| disk.idle_time.0)?,
            working,
            transfers: grown(|disk| disk.read_ops.into())? + grown(|disk| disk.write_ops.into())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Ticks, Timetable, raw::RawTransfer};

    const DISK: DiskId = DiskId {
        number: 0,
        generation: 1,
    };
    const SECOND: u64 = 10_000_000;

    /// A disk whose counters a test moves second by second.
    struct Story {
        disks: Disks,
        second: u64,
        now: RawDiskCounters,
    }

    impl Story {
        fn new() -> Self {
            let mut disks = Disks::new();
            let list = RawDisk {
                id: DISK,
                media: Media::Hdd,
                fixed: true,
            };
            disks.list.keep(Mono(0), Ok(vec![list]));
            let now = RawDiskCounters {
                query_time: Ticks(70 * SECOND),
                ..Default::default()
            };
            let mut story = Self {
                disks,
                second: 0,
                now,
            };
            story.sample();
            story
        }

        /// One second in which the disk was busy for this part of it and finished some transfers.
        fn busy(&mut self, share: f64, transfers: u32, each: u64) -> DiskSample {
            self.now.query_time.0 += SECOND;
            self.now.idle_time.0 += SECOND - (share * SECOND as f64) as u64;
            self.now.read_ops = self.now.read_ops.wrapping_add(transfers);
            self.now.read_time.0 += u64::from(transfers) * each;
            self.now.bytes.read += u64::from(transfers) * 4096;
            self.sample()
        }

        fn sample(&mut self) -> DiskSample {
            self.second += 1;
            let now = Mono(self.second * 1000);
            let reading = Reading {
                at: now,
                data: Ok(self.now),
            };
            self.disks.take(&RawTick {
                disks: vec![(DISK, reading)],
                ..Default::default()
            });
            self.look(now)
        }

        fn look(&mut self, now: Mono) -> DiskSample {
            let table = Timetable::at_start(now);
            let moment = Moment {
                now,
                filetime: 0,
                table: &table,
            };
            self.disks.disks(moment, None).get().unwrap()[0].clone()
        }
    }

    #[test]
    fn a_disk_that_finishes_nothing_gets_slower_and_slower() {
        let mut story = Story::new();
        assert_eq!(story.busy(0.5, 100, 50_000).latency, Sig::Value(5.));
        // It works for the last tenth of this second, and then all the time.
        assert_eq!(story.busy(0.1, 0, 0).latency, Sig::Value(100.));
        for second in 1..=30_u16 {
            let disk = story.busy(1., 0, 0);
            assert_eq!(disk.latency, Sig::Value(100. + 1000. * f32::from(second)));
            assert_eq!(disk.active, Sig::Value(Ratio::FULL));
            assert_eq!(disk.read_ops, Sig::Value(0.));
        }
        let done = story.busy(1., 1, 31 * SECOND);
        assert_eq!(done.latency, Sig::Value(31_000.));
        assert_eq!(story.busy(1., 0, 0).latency, Sig::Value(1000.));
        // Nothing to do, so nothing is left that it could wait for.
        let idle = story.busy(0., 0, 0);
        assert_eq!(idle.latency, Sig::Value(0.));
        assert_eq!(idle.active, Sig::Value(Ratio::ZERO));
    }

    #[test]
    fn a_clock_that_stands_still_gives_nothing_and_loses_nothing() {
        let mut story = Story::new();
        story.busy(0.5, 100, 50_000);
        let same = story.sample();
        assert_eq!(same.active, Sig::Unavailable(NOT_YET));
        assert_eq!(same.latency, Sig::Unavailable(NOT_YET));
        assert_eq!(same.read, Sig::Unavailable(NOT_YET));
        assert_eq!(same.queue, Sig::Value(0));
        // Two seconds have passed since the last reading that was really new.
        assert_eq!(story.busy(0.5, 100, 50_000).read_ops, Sig::Value(50.));
    }

    #[test]
    fn a_disk_that_started_again_is_compared_with_nothing() {
        let mut story = Story::new();
        story.busy(1., 0, 0);
        story.now = RawDiskCounters {
            query_time: Ticks(SECOND),
            ..Default::default()
        };
        let again = story.sample();
        assert_eq!(again.active, Sig::Unavailable(NOT_YET));
        assert_eq!(again.read, Sig::Unavailable(NOT_YET));
        assert_eq!(story.busy(1., 0, 0).latency, Sig::Value(1000.));
    }

    #[test]
    fn sleep_is_no_time_in_which_a_disk_worked() {
        let mut story = Story::new();
        story.busy(1., 0, 0);
        story.disks.slept();
        story.second += 8 * 3600;
        assert_eq!(story.busy(1., 0, 0).latency, Sig::Unavailable(NOT_YET));
        assert_eq!(story.busy(1., 0, 0).latency, Sig::Value(1000.));
    }

    #[test]
    fn one_disk_that_fails_does_not_hide_the_others() {
        let mut story = Story::new();
        story.busy(0.5, 100, 50_000);
        let other = DiskId { number: 1, ..DISK };
        let reading = Reading {
            at: Mono(2000),
            data: Err(Why::SourceFailed),
        };
        story.disks.list.keep(Mono(0), Err(Why::AccessDenied));
        story.disks.take(&RawTick {
            disks: vec![(other, reading)],
            ..Default::default()
        });
        let table = Timetable::at_start(Mono(2000));
        let moment = Moment {
            now: Mono(2000),
            filetime: 0,
            table: &table,
        };
        let disks = story.disks.disks(moment, None);
        let [good, bad] = &disks.get().unwrap()[..] else {
            panic!("{disks:?}");
        };
        assert_eq!(good.latency, Sig::Value(5.));
        assert_eq!(bad.latency, Sig::Unavailable(Why::SourceFailed));
        assert_eq!(bad.queue, Sig::Unavailable(Why::SourceFailed));
        // Nobody could say what kind of disks these are, so they count.
        assert_eq!((good.media, good.fixed), (Media::Unknown, true));
    }

    fn volume(letter: char, disks: &[u32], windows: bool, pagefile: bool) -> RawVolume {
        let disk = |number: &u32| DiskId {
            number: *number,
            generation: 1,
        };
        RawVolume {
            letter,
            disks: disks.iter().map(disk).collect(),
            windows,
            pagefile,
        }
    }

    #[test]
    fn a_role_is_missing_when_the_map_has_a_hole() {
        let whole = [
            volume('C', &[0], true, false),
            volume('D', &[1, 2], false, true),
            volume('E', &[3], false, false),
        ];
        let known = roles(&whole, Some('e')).into_value().unwrap();
        let of = |number| {
            let id = DiskId {
                number,
                generation: 1,
            };
            let roles = known[&id];
            (roles.windows, roles.pagefile, roles.focus)
        };
        assert_eq!(of(0), (true, false, false));
        assert_eq!(of(2), (false, true, false));
        assert_eq!(of(3), (false, false, true));
        let hole = [
            volume('C', &[0], true, false),
            volume('D', &[], false, true),
        ];
        assert_eq!(roles(&hole, None).why(), Some(Why::SourceFailed));
        assert_eq!(roles(&whole[1..], None).why(), Some(Why::SourceFailed));
        // A drive that nobody needs may be unknown.
        let odd = [
            volume('C', &[0], true, false),
            volume('X', &[], false, false),
        ];
        assert!(roles(&odd, None).value().is_some());
    }

    #[test]
    fn free_space_is_never_more_than_all_space() {
        let drive = volume('C', &[0], true, false);
        let space = |free, total| {
            vec![RawSpace {
                letter: 'C',
                free: Sig::Value(free),
                total: Sig::Value(total),
            }]
        };
        let good = space(10, 100);
        assert_eq!(
            space_on(&drive, Sig::Value(&good)),
            [Sig::Value(10), Sig::Value(100)]
        );
        for wrong in [space(101, 100), space(0, 0)] {
            let failed = [Sig::Unavailable(Why::SourceFailed); 2];
            assert_eq!(space_on(&drive, Sig::Value(&wrong)), failed);
        }
        let other = volume('D', &[0], false, false);
        let unread = [Sig::Unavailable(Why::NotSupported); 2];
        assert_eq!(space_on(&other, Sig::Value(&good)), unread);
    }

    #[test]
    fn bytes_and_transfers_have_their_own_places() {
        let mut story = Story::new();
        story.now.bytes = RawTransfer {
            read: 1000,
            write: 200,
        };
        (story.now.read_ops, story.now.write_ops) = (30, 4);
        story.now.queue = 7;
        let disk = story.busy(1., 0, 0);
        assert_eq!(
            (disk.read, disk.write),
            (Sig::Value(1000.), Sig::Value(200.))
        );
        assert_eq!(
            (disk.read_ops, disk.write_ops),
            (Sig::Value(30.), Sig::Value(4.))
        );
        assert_eq!(disk.queue, Sig::Value(7));
    }
}
