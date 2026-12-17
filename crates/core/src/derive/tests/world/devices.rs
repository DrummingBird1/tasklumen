//! What the devices of this PC have counted after a number of milliseconds.

use super::*;

pub(super) fn cpu(at: u64) -> RawCpu {
    let lps = LPS as u64;
    let lp = RawLp {
        idle: Ticks((WHOLE - BUSY) / lps * at),
        kernel: Ticks((WHOLE - BUSY / 2) / lps * at),
        user: Ticks(BUSY / 2 / lps * at),
        dpc: Ticks(MS / 200 * at),
        interrupt: Ticks(MS / 200 * at),
    };
    RawCpu {
        per_lp: vec![lp; LPS],
    }
}

pub(super) fn memory(at: u64) -> RawMem {
    let at = at as u32;
    RawMem {
        total: 8 << 30,
        available: 4 << 30,
        commit: Sig::Value(0),
        commit_limit: Sig::Unavailable(Why::SourceFailed),
        paged_pool: Sig::Value(0),
        nonpaged_pool: Sig::Value(0),
        paging: Sig::Value(RawPaging {
            read_ops: at * 2,
            pages_read: at * 3,
            pages_written: at * 7,
        }),
    }
}

pub(super) fn disk(number: u32) -> DiskId {
    DiskId {
        number,
        generation: 1,
    }
}

pub(super) fn raw_disk(number: u32) -> RawDisk {
    RawDisk {
        id: disk(number),
        media: Media::Ssd,
        fixed: true,
    }
}

pub(super) fn volume(letter: char, number: u32) -> RawVolume {
    RawVolume {
        letter,
        disks: vec![disk(number)],
        windows: letter == 'C',
        pagefile: letter == 'C',
    }
}

pub(super) fn space(letter: char) -> RawSpace {
    RawSpace {
        letter,
        free: Sig::Value(1),
        total: Sig::Value(2),
    }
}

/// It works for a quarter of the time. The first disk needs half a millisecond for a transfer.
pub(super) fn disk_counters(at: u64, number: u32) -> RawDiskCounters {
    RawDiskCounters {
        bytes: RawTransfer {
            read: 7000 * at,
            write: 1000 * at,
        },
        read_ops: 2 * (number + 1) * at as u32,
        write_ops: 3 * (number + 1) * at as u32,
        read_time: Ticks(MS * at),
        write_time: Ticks(MS / 2 * 3 * at),
        idle_time: Ticks(MS / 4 * 3 * at),
        query_time: Ticks(MS * at),
        queue: 1,
    }
}

pub(super) fn nic(at: u64, id: u64) -> RawNic {
    RawNic {
        id: NicId(id),
        rx: 5 * id * at,
        tx: id * at,
        link: Sig::Unavailable(Why::NotSupported),
    }
}

pub(super) fn tcp(at: u64) -> RawTcp {
    RawTcp {
        v4: RawSegments {
            sent: at,
            resent: at as u32,
        },
        v6: RawSegments {
            sent: 2 * at,
            resent: 0,
        },
    }
}

pub(super) fn card(at: u64) -> RawGpu {
    let engine = |kind, per_ms| RawEngine {
        kind,
        running: Sig::Value(Ticks(per_ms * at)),
    };
    RawGpu {
        id: CARD,
        kind: GpuKind::Gpu,
        engines: vec![
            engine(EngineKind::Graphics, MS / 10),
            engine(EngineKind::Copy, MS / 10 * 3),
        ],
        memory: Sig::Unavailable(Why::SourceFailed),
    }
}
