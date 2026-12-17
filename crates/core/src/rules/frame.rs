//! What the rules see of one moment.

use crate::model::{
    AppTable, CpuSample, DiskSample, GpuSample, MemSample, Mono, NetSample, NicSample, PowerSample,
    ProcSnapshot, Sec, ServiceLink, ServiceRow, Sig, SignalId, Snapshot, SysEvent, ThermalSample,
    VolumeSample, WindowSample,
};

/// A view of a [`Snapshot`]. It borrows everything and adds nothing.
///
/// It leaves out what no rule uses, such as ports and the people who are signed in.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub now: Mono,
    /// Seconds since 1970, UTC. For the history only: the rules measure time with `now`.
    pub unix_s: i64,
    pub cpu: &'a Sec<CpuSample>,
    pub mem: &'a Sec<MemSample>,
    pub disks: &'a Sec<Vec<DiskSample>>,
    pub vols: &'a Sec<Vec<VolumeSample>>,
    pub nics: &'a Sec<Vec<NicSample>>,
    pub net: &'a Sec<NetSample>,
    pub gpus: &'a Sec<Vec<GpuSample>>,
    pub power: &'a Sec<PowerSample>,
    pub thermal: &'a Sec<ThermalSample>,
    /// Only if the list was read for this moment. So no reading of a process counts twice.
    pub procs: Option<&'a ProcSnapshot>,
    /// The apps of the newest list, also when that list is older than this moment. The titles are
    /// always right; the sums are new only together with `procs`.
    pub apps: &'a Sec<AppTable>,
    pub services: &'a Sec<Vec<ServiceRow>>,
    /// Not one of these: the optional service of Tasklumen.
    pub service: ServiceLink,
    pub windows: &'a Sec<WindowSample>,
    pub signin: Sig<u64>,
    pub last_start: Sig<Mono>,
    pub restart_pending: Sig<bool>,
    pub events: &'a [SysEvent],
    snapshot: &'a Snapshot,
}

impl Frame<'_> {
    /// See [`Snapshot::signal`].
    pub fn signal(&self, id: SignalId) -> Sig<()> {
        self.snapshot.signal(id)
    }
}

impl<'a> From<&'a Snapshot> for Frame<'a> {
    fn from(snapshot: &'a Snapshot) -> Self {
        let procs_are_new = snapshot.procs.at >= snapshot.at;
        Self {
            now: snapshot.at,
            unix_s: snapshot.unix_s,
            cpu: &snapshot.cpu,
            mem: &snapshot.mem,
            disks: &snapshot.disks,
            vols: &snapshot.vols,
            nics: &snapshot.nics,
            net: &snapshot.net,
            gpus: &snapshot.gpus,
            power: &snapshot.power,
            thermal: &snapshot.thermal,
            procs: snapshot.procs.get().filter(|_| procs_are_new),
            apps: &snapshot.apps,
            services: &snapshot.services,
            service: snapshot.caps.service,
            windows: &snapshot.windows,
            signin: snapshot.signin,
            last_start: snapshot.last_start,
            restart_pending: snapshot.restart_pending,
            events: &snapshot.events,
            snapshot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProcList, Why};

    #[test]
    fn a_list_of_processes_counts_only_once() {
        let mut snapshot = Snapshot::empty(1, Mono(1000), 0, Why::NotSampledYet);
        assert!(Frame::from(&snapshot).procs.is_none());
        let list = ProcList {
            rows: Vec::new(),
            ended: Vec::new(),
            period_ms: 5000,
            missed: Sig::Value(0),
            disk: None,
            net: None,
            gpu: None,
        };
        snapshot.procs = Sec::new(Mono(1002), list.into());
        assert!(Frame::from(&snapshot).procs.is_some());
        snapshot.at = Mono(2000);
        assert!(Frame::from(&snapshot).procs.is_none());
    }
}
