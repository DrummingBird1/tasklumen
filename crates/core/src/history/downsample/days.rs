//! What every app used on each day, not only those that used the most.

use super::{
    apps::{Apps, Usage},
    part::App,
};
use crate::{
    history::{AppTotal, NetTotal, TimeRange},
    model::Ticks,
};
use std::{collections::BTreeMap, sync::Arc};

pub(super) const DAY: i64 = crate::history::DAY as i64;

#[derive(Clone, Debug, Default)]
pub(super) struct Days(BTreeMap<Place, Sums>);

/// The number of the day since 1970, and that of the app. `None`: all apps that have no row of their
/// own.
type Place = (i64, Option<u32>);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sums {
    cov_ms: u64,
    cpu: Ticks,
    io: u64,
    net_ms: u64,
    rx: f64,
    tx: f64,
    metered: f64,
}

impl Days {
    /// The apps ran for a part of this day.
    pub(super) fn add_time(&mut self, day: i64, ms: u32, usage: &BTreeMap<u32, Usage>) {
        let others = usage.values().any(|app| !app.own).then_some(None);
        let own = usage.iter().filter(|(_, app)| app.own);
        for number in own.map(|(number, _)| Some(*number)).chain(others) {
            self.at(day, number).cov_ms += u64::from(ms);
        }
    }

    pub(super) fn add_used(&mut self, day: i64, app: Option<u32>, cpu: Ticks, io: u64) {
        let sums = self.at(day, app);
        sums.cpu.0 = sums.cpu.0.saturating_add(cpu.0);
        sums.io = sums.io.saturating_add(io);
    }

    /// `metered`: the connection costs money at the moment.
    pub(super) fn add_net(
        &mut self,
        day: i64,
        ms: u32,
        usage: &BTreeMap<u32, Usage>,
        metered: bool,
    ) {
        let seconds = f64::from(ms) / 1000.;
        let mut others_have_time = false;
        for (number, app) in usage {
            let Some(net) = app.net else { continue };
            let sums = self.at(day, app.own.then_some(*number));
            if app.own || !others_have_time {
                sums.net_ms += u64::from(ms);
            }
            others_have_time |= !app.own;
            let (rx, tx) = (f64::from(net.rx) * seconds, f64::from(net.tx) * seconds);
            sums.rx += rx;
            sums.tx += tx;
            if metered {
                sums.metered += rx + tx;
            }
        }
    }

    fn at(&mut self, day: i64, app: Option<u32>) -> &mut Sums {
        self.0.entry((day, app)).or_default()
    }

    /// Everything that was not taken yet, with the time at which each day begins.
    pub(super) fn all(&self, apps: &Apps) -> Vec<(i64, AppTotal)> {
        let news = self.0.iter().filter(|(_, sums)| sums.cov_ms > 0);
        news.map(|((day, number), sums)| (day * DAY, sums.total(*number, apps)))
            .collect()
    }

    /// Hands out the whole seconds and KiB, which is what a file keeps. The rest stays for the next
    /// time, so nothing is lost by rounding.
    pub(super) fn take(&mut self, apps: &Apps) -> Vec<(i64, AppTotal)> {
        let mut taken = Vec::new();
        for ((day, number), sums) in &mut self.0 {
            if sums.cov_ms > 0 {
                taken.push((day * DAY, sums.take_whole().total(*number, apps)));
            }
        }
        let newest = self.0.last_key_value().map(|((day, _), _)| *day);
        self.0.retain(|(day, _), _| Some(*day) == newest);
        taken
    }

    /// Adds what this app used to the others.
    pub(super) fn leave_out(&mut self, number: u32) {
        let place = |(_, app): &Place| *app == Some(number);
        let hidden: Vec<_> = self.0.extract_if(.., |one, _| place(one)).collect();
        for ((day, _), sums) in hidden {
            let others = self.at(day, None);
            // They ran at the same time.
            others.cov_ms = others.cov_ms.max(sums.cov_ms);
            others.net_ms = others.net_ms.max(sums.net_ms);
            others.cpu.0 += sums.cpu.0;
            others.io += sums.io;
            others.rx += sums.rx;
            others.tx += sums.tx;
            others.metered += sums.metered;
        }
    }

    /// Drops every day that this time touches. A day has no finer parts.
    pub(super) fn forget(&mut self, range: TimeRange) {
        self.0
            .retain(|(day, _), _| day * DAY >= range.end || (day + 1) * DAY <= range.start);
    }
}

impl Sums {
    fn take_whole(&mut self) -> Self {
        let whole = |value: &mut u64, unit: u64| {
            let whole = *value / unit * unit;
            *value -= whole;
            whole
        };
        let whole_kib = |value: &mut f64| {
            let whole = (*value / 1024.).floor() * 1024.;
            *value -= whole;
            whole
        };
        let mut taken = Self {
            cov_ms: whole(&mut self.cov_ms, 1000),
            cpu: Ticks(whole(&mut self.cpu.0, 10_000)),
            io: whole(&mut self.io, 1024),
            net_ms: whole(&mut self.net_ms, 1000),
            ..Self::default()
        };
        if taken.cov_ms == 0 {
            // The app has just started, but a row needs at least one second.
            taken.cov_ms = 1000;
            self.cov_ms = 0;
        }
        if taken.net_ms > 0 {
            taken.rx = whole_kib(&mut self.rx);
            taken.tx = whole_kib(&mut self.tx);
            taken.metered = whole_kib(&mut self.metered);
        }
        taken
    }

    fn total(&self, number: Option<u32>, apps: &Apps) -> AppTotal {
        let app = number.and_then(|number| apps.get(number)).cloned();
        let app = app.unwrap_or_else(|| Arc::new(App::others()));
        let seconds = |ms: u64| u32::try_from(ms / 1000).unwrap_or(u32::MAX);
        AppTotal {
            key: app.key.clone(),
            name: app.name.clone(),
            kind: app.kind,
            publisher: app.publisher.clone(),
            cov_s: seconds(self.cov_ms),
            cpu_ms: self.cpu.0 / 10_000,
            io: self.io,
            net: (self.net_ms > 0).then(|| NetTotal {
                cov_s: seconds(self.net_ms),
                rx: self.rx as u64,
                tx: self.tx as u64,
                metered: self.metered as u64,
            }),
        }
    }
}
