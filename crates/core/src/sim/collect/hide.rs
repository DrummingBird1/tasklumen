//! A PC that does not tell everything: each value can be missing on a real one.

use crate::model::{Media, Sig, SignalId, Why, raw::New, raw::RawTick};
use std::sync::Arc;

const WHY: Why = Why::AccessDenied;

fn fail<T>(reading: &mut New<T>) {
    if let Some(reading) = reading {
        reading.data = Err(WHY);
    }
}

/// Changes a reading, if there is one.
fn change<T>(reading: &mut New<T>, change: impl FnOnce(&mut T)) {
    if let Some(Ok(data)) = reading.as_mut().map(|reading| reading.data.as_mut()) {
        change(data);
    }
}

pub(super) fn hide(signal: SignalId, tick: &mut RawTick) {
    use SignalId as S;
    match signal {
        S::CpuTotal | S::CpuPerLp | S::CpuInterrupts => fail(&mut tick.cpu),
        S::CpuLimit => fail(&mut tick.processor_power),
        S::CpuSpeed => change(&mut tick.page_counters, |now| {
            now.performance = Sig::Unavailable(WHY);
        }),
        S::MemTotal | S::MemAvailable => fail(&mut tick.mem),
        S::MemCommit => change(&mut tick.mem, |mem| mem.commit = Sig::Unavailable(WHY)),
        S::MemCommitLimit => {
            change(&mut tick.mem, |mem| {
                mem.commit_limit = Sig::Unavailable(WHY)
            });
        }
        S::MemPageReads | S::MemPages => {
            change(&mut tick.mem, |mem| mem.paging = Sig::Unavailable(WHY));
        }
        S::MemComposition => change(&mut tick.page_counters, |now| {
            now.memory = Sig::Unavailable(WHY);
        }),
        S::DiskActive
        | S::DiskLatency
        | S::DiskRead
        | S::DiskWrite
        | S::DiskReadOps
        | S::DiskWriteOps
        | S::DiskQueue => tick
            .disks
            .iter_mut()
            .for_each(|(_, now)| now.data = Err(WHY)),
        S::DiskMedia => change(&mut tick.disk_list, |disks| {
            disks
                .iter_mut()
                .for_each(|disk| disk.media = Media::Unknown);
        }),
        S::DiskFixed => fail(&mut tick.disk_list),
        S::DiskRoles | S::VolMap => fail(&mut tick.volumes),
        S::DiskTemp => fail(&mut tick.disk_temps),
        S::VolFree => change(&mut tick.space, |space| {
            space
                .iter_mut()
                .for_each(|drive| drive.free = Sig::Unavailable(WHY));
        }),
        S::VolTotal => change(&mut tick.space, |space| {
            space
                .iter_mut()
                .for_each(|drive| drive.total = Sig::Unavailable(WHY));
        }),
        S::NicRx | S::NicTx => fail(&mut tick.nics),
        S::NicLink => change(&mut tick.nics, |nics| {
            nics.iter_mut()
                .for_each(|nic| nic.link = Sig::Unavailable(WHY));
        }),
        S::NicDefault => fail(&mut tick.route),
        S::TcpSent | S::TcpResent => fail(&mut tick.tcp),
        S::NetOnline => fail(&mut tick.online),
        S::NetMetered => fail(&mut tick.metered),
        S::GpuLoad => change(&mut tick.gpus, |cards| {
            for engine in cards.iter_mut().flat_map(|card| &mut card.engines) {
                engine.running = Sig::Unavailable(WHY);
            }
        }),
        S::GpuDedicated | S::GpuDedicatedTotal => change(&mut tick.gpus, |cards| {
            cards
                .iter_mut()
                .for_each(|card| card.memory = Sig::Unavailable(WHY));
        }),
        S::GpuTemp | S::GpuFan | S::GpuPower => fail(&mut tick.gpu_sensors),
        S::ThermalLimit | S::ThermalReason => fail(&mut tick.thermal_zones),
        S::PowerMode => fail(&mut tick.power_mode),
        S::PowerSource => fail(&mut tick.power_source),
        S::SessionSignin | S::SessionLastStart => fail(&mut tick.signin),
        S::UpdateRestartPending => fail(&mut tick.restart_pending),
        S::ProcDisk => {
            change(&mut tick.disk_counters, |right| *right = false);
            change(&mut tick.procs, |procs| {
                for process in &mut Arc::make_mut(procs).rows {
                    process.disk = Sig::Unavailable(WHY);
                }
            });
        }
        S::ProcNet => fail(&mut tick.extra),
        S::ProcGpu => fail(&mut tick.gpu_procs),
        S::ProcMaxThreadCpu => change(&mut tick.procs, |procs| {
            for process in &mut Arc::make_mut(procs).rows {
                process.busiest_thread = None;
            }
        }),
        // All of these come with the list of processes.
        S::ProcList
        | S::ProcCpu
        | S::CpuIdlePrio
        | S::ProcWsPrivate
        | S::ProcCommit
        | S::ProcHandles
        | S::ProcThreads
        | S::ProcIo
        | S::ProcStarted => fail(&mut tick.procs),
        S::WinHung => fail(&mut tick.windows),
        S::WinFocus => fail(&mut tick.front),
        S::SvcPids => fail(&mut tick.services),
        S::EvUpdate | S::EvDefender | S::EvLowCommit | S::EvFwLimit | S::EvThermal => {
            tick.events.retain(|event| event.signal != signal);
            for (source, state) in &mut tick.event_sources {
                if *source == signal {
                    *state = Sig::Unavailable(WHY);
                }
            }
        }
    }
}
