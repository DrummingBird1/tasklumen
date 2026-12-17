//! Plays a PC through the rules, second by second, and writes down what a user would read.

use super::{english, pc::Pc};
use std::fmt::Write;
use tasklumen_core::{
    model::{Column, Mono, PerfView, SignalId, Snapshot},
    rules::{
        ActionId, Arg, ArgName, Basis, Engine, Evidence, Finding, Frame, HeadId, Picture, Proof,
        ReasonId, RuleId, Slot, Standing, Thresholds, Unsure, VariantId, Verdict, VerdictState,
    },
};

pub(super) struct Story {
    pub pc: Pc,
    pub engine: Engine,
    /// What was said in each frame, and how many milliseconds after the beginning.
    pub said: Vec<(u64, Verdict)>,
    /// When the first frame was, or when the PC woke up.
    woke: Mono,
    /// Frames since then.
    frames: u32,
    text: String,
}

/// The whole story stands in the output of the test, also if a test fails in the middle of it.
impl Drop for Story {
    fn drop(&mut self) {
        print!("{}", self.text);
    }
}

impl Story {
    pub(super) fn new(title: &str, pc: Pc) -> Self {
        Self {
            pc,
            engine: Engine::new(Thresholds::default()),
            said: Vec::new(),
            woke: Pc::BEGINS,
            frames: 0,
            text: format!("\n{title}\n"),
        }
    }

    /// A PC that stays as it is for so many seconds.
    pub(super) fn of(title: &str, pc: Pc, seconds: u64) -> Self {
        let mut story = Self::new(title, pc);
        story.until(seconds);
        story
    }

    /// Plays all frames up to this second: the first one at 0, the second one 150 milliseconds
    /// later, and then one in each second.
    ///
    /// What changes in the PC after `until(30)` is in the frame at 31 for the first time.
    pub(super) fn until(&mut self, second: u64) -> &mut Self {
        let end = Mono(Pc::BEGINS.0 + second * 1000);
        while self.next() <= end {
            self.frame(self.next());
        }
        self
    }

    /// The next frame comes so many seconds too late.
    pub(super) fn waits(&mut self, seconds: u64) {
        self.frame(Mono(self.next().0 + seconds * 1000));
    }

    /// The PC sleeps.
    pub(super) fn sleeps(&mut self, seconds: u64) {
        self.woke = self.pc.sleep(seconds);
        self.frames = 0;
        self.engine.resumed(self.woke);
        let time = self.time();
        writeln!(
            self.text,
            "{time:>7} s  (The PC slept for {seconds} seconds.)"
        )
        .unwrap();
    }

    fn next(&self) -> Mono {
        let period = self.pc.periods.fast * 1000;
        let since = match self.frames {
            0 => 0,
            1 => 150,
            _ => ((self.pc.now().0 - self.woke.0) / period + 1) * period,
        };
        Mono(self.woke.0 + since)
    }

    fn frame(&mut self, at: Mono) {
        self.pc.wanted = self.engine.needs();
        let snapshot = self.pc.read(at);
        let verdict = self.engine.tick(&Frame::from(&snapshot));
        self.frames += 1;
        self.said.push((at.0 - Pc::BEGINS.0, verdict));
        self.write();
        self.check(&snapshot);
    }

    /// Seconds since the beginning.
    fn time(&self) -> f64 {
        (self.pc.now().0 - Pc::BEGINS.0) as f64 / 1000.
    }

    pub(super) fn last(&self) -> &Verdict {
        &self.said.last().unwrap().1
    }

    /// What was said at this second.
    pub(super) fn at(&self, second: u64) -> &Verdict {
        let frame = self.said.iter().rfind(|(at, _)| *at <= second * 1000);
        &frame.unwrap().1
    }

    /// Each change of the sentence with its second, such as "3 cpu-named early, 15 cpu-named".
    pub(super) fn told(&self) -> String {
        let mut told: Vec<(f64, String)> = Vec::new();
        for (at, verdict) in &self.said {
            let kind = kind(verdict);
            if told.last().is_none_or(|(_, last)| *last != kind) {
                told.push((*at as f64 / 1000., kind));
            }
        }
        let told = told.iter().map(|(at, kind)| format!("{at} {kind}"));
        told.collect::<Vec<_>>().join(", ")
    }

    pub(super) fn sentence(&self) -> String {
        english::sentence(self.last())
    }

    pub(super) fn button(&self) -> String {
        english::button(self.last()).unwrap_or_default()
    }

    /// The lines below the sentence, such as "update-restart, space-low".
    pub(super) fn also(&self) -> String {
        let names = self.last().also.iter().map(|it| it.variant.name());
        names.collect::<Vec<_>>().join(", ")
    }

    /// Writes down everything again when a word of it changed, and not when a number did.
    fn write(&mut self) {
        let [.., (_, before), (_, verdict)] = &self.said[..] else {
            let (_, first) = &self.said[0];
            let page = page(first);
            writeln!(self.text, "{:>7} s  {page}", 0).unwrap();
            return;
        };
        if words(before) != words(verdict) {
            let page = page(verdict);
            writeln!(self.text, "{:>7} s  {page}", self.time()).unwrap();
        }
    }

    /// What holds in every frame of every story.
    fn check(&self, snapshot: &Snapshot) {
        let verdict = self.last();
        let age = snapshot.at.0 - self.woke.0;
        let when = format!("at {} s: {}", self.time(), kind(verdict));

        let found = verdict.state == VerdictState::Finding;
        assert_eq!(verdict.headline.is_some(), found, "{when}");
        assert!(found || !(verdict.early || verdict.ended), "{when}");
        assert!(!(verdict.early && verdict.ended), "{when}");
        assert!(verdict.args().fit(verdict.variant()), "{when}");
        let text = english::sentence(verdict);
        assert!(!text.contains('{'), "{when}: {text}");
        if let Some((note, args)) = verdict.note() {
            let names: Vec<ArgName> = args.iter().map(|(name, _)| name).collect();
            assert_eq!(names, note.args(), "{when}");
        }

        match verdict.state {
            VerdictState::Checking => assert!(age < 20_000, "{when}"),
            VerdictState::Calm => {
                let was_calm = self.said.iter().rev().nth(1);
                let stays = was_calm.is_some_and(|(_, it)| it.state == VerdictState::Calm);
                assert!(stays || age >= 10_000, "{when}");
            }
            VerdictState::Finding => {
                assert!(!verdict.early || age >= 3000, "{when}");
            }
            VerdictState::NotSure(_) => {}
        }
        check_proof(verdict, &when);
        check_numbers(verdict, &when);
        if let Some(proof) = &verdict.proof {
            check_apps(verdict, &proof.picture, snapshot, &when);
        }
        self.check_easing(&when);
        check_heads(verdict, snapshot, &when);

        let headline = verdict.headline.as_ref();
        for one in headline.into_iter().chain(&verdict.also) {
            check_finding(one, &when);
            if !verdict.ended || Some(one) != headline {
                check_device(verdict, one, &when);
            }
        }
        if let Some(headline) = headline {
            assert_eq!(headline.slot, Slot::Headline, "{when}");
            assert!(
                verdict.ended || headline.score >= 30.,
                "{when}: {}",
                headline.score
            );
            let asks = matches!(
                headline.action,
                Some(ActionId::AskToClose | ActionId::AskToReopen)
            );
            assert!(!(verdict.ended && asks), "{when}");
        }
        let mut rules: Vec<RuleId> = verdict.also.iter().map(|it| it.rule).collect();
        rules.extend(headline.map(|it| it.rule));
        rules.sort_unstable();
        rules.dedup();
        let count = verdict.also.len() + headline.iter().count();
        assert_eq!(rules.len(), count, "{when}: two findings of one rule");
        assert!(verdict.also.is_empty() || verdict.state != VerdictState::Checking);
        assert!(verdict.also.iter().all(|it| it.score >= 15.), "{when}");
    }
}

impl Story {
    /// "A little better" does not come and go.
    fn check_easing(&self, when: &str) {
        let is_shown = |verdict: &Verdict| {
            let reason = verdict.proof.as_ref().map(|proof| proof.reason);
            reason == Some(ReasonId::Easing)
        };
        let mut said = self.said.iter().rev();
        let (now, last) = said.next().unwrap();
        let before: Vec<_> = said
            .take_while(|(at, it)| now - at <= 4000 && it.variant() == last.variant())
            .map(|(_, it)| is_shown(it))
            .collect();
        let mut changes = before.windows(2).filter(|pair| pair[0] != pair[1]);
        let changed = before.first().is_some_and(|it| *it != is_shown(last));
        assert!(!changed || changes.next().is_none(), "{when}");
    }
}

/// A number stands on the right side of the limit beside it, as it is written.
fn check_numbers(verdict: &Verdict, when: &str) {
    let Some(proof) = &verdict.proof else {
        return;
    };
    let said = verdict.args();
    let find = |name| proof.args.get(name).or_else(|| said.get(name));
    let (value, limit) = match proof.reason {
        ReasonId::MemPaging | ReasonId::MemLimit | ReasonId::MemLowGrowing => {
            let Some(Arg::Bytes(free)) = find(ArgName::Free) else {
                return;
            };
            let Some(Arg::Bytes(limit)) = find(ArgName::Limit) else {
                panic!("{when}: {proof:?}");
            };
            // Less is worse here.
            (*limit as f64, *free as f64)
        }
        ReasonId::DiskWait
        | ReasonId::DiskLikely
        | ReasonId::DiskSlow
        | ReasonId::DiskSlowPlain => {
            let (latency, limit) = (find(ArgName::Latency), find(ArgName::Limit));
            let (Some(Arg::Latency(latency)), Some(Arg::Latency(limit))) = (latency, limit) else {
                panic!("{when}: {proof:?}");
            };
            (f64::from(*latency), f64::from(*limit))
        }
        _ => return,
    };
    assert!(value >= limit * 0.999, "{when}: {value} {limit} {proof:?}");
}

/// The parts of the picture are the whole, and the lit one has the number of the sentence.
fn check_apps(verdict: &Verdict, picture: &Picture, snapshot: &Snapshot, when: &str) {
    let Picture::Apps {
        by,
        bars,
        others,
        no_app,
        free,
    } = picture
    else {
        return;
    };
    let number = |arg: &Arg| match arg {
        Arg::Bytes(bytes) => *bytes as f64,
        Arg::Share(share) => f64::from(share.get()),
        Arg::Speed(speed) | Arg::Bits(speed) => f64::from(*speed),
        _ => panic!("{when}: {arg:?}"),
    };
    assert!(!bars.is_empty() && bars.len() <= 12, "{when}: {bars:?}");
    let lit: Vec<_> = bars.iter().filter(|bar| bar.lit).collect();
    assert!(lit.len() <= 1, "{when}: {bars:?}");
    assert!(lit.is_empty() || bars[0].lit, "{when}: {bars:?}");
    let rest = &bars[lit.len()..];
    assert!(
        rest.is_sorted_by(|one, next| number(&one.value) >= number(&next.value)),
        "{when}: {bars:?}"
    );

    let said = verdict.args();
    let name = match verdict.variant() {
        VariantId::MemLowNamed => Some(ArgName::Size),
        VariantId::CpuNamed | VariantId::CpuForeground => Some(ArgName::Share),
        VariantId::UpdateInstalling | VariantId::UpdateMaintenance => Some(ArgName::Pct),
        VariantId::AvScan | VariantId::AvBusy => Some(ArgName::Pct),
        VariantId::DiskBusyNamed | VariantId::NetFullNamed => Some(ArgName::Speed),
        _ => None,
    };
    if let Some(name) = name {
        let value = lit.first().map(|bar| &bar.value);
        assert_eq!(value, said.get(name), "{when}: {bars:?}");
    }

    let whole = match by {
        Column::Memory => snapshot.mem.get().map(|mem| mem.total),
        Column::Commit => snapshot
            .mem
            .get()
            .and_then(|mem| mem.commit_limit.into_value()),
        _ => None,
    };
    let parts = bars.iter().map(|bar| &bar.value);
    let parts = parts.chain([others, no_app, free].into_iter().flatten());
    let sum: f64 = parts.map(number).sum();
    if let (Some(whole), Some(_)) = (whole, no_app) {
        let off = (sum / whole as f64 - 1.).abs();
        assert!(off <= 0.02, "{when}: {sum} of {whole}");
    }
    if let (Column::Cpu, Some(_)) = (by, no_app) {
        assert!(sum <= 1.02, "{when}: {sum}");
        if let Some(Arg::Share(pct)) = said.get(ArgName::Pct).filter(|_| {
            matches!(
                verdict.variant(),
                VariantId::CpuNamed | VariantId::CpuMany | VariantId::CpuBusy
            )
        }) {
            let off = (sum / f64::from(pct.get()) - 1.).abs();
            assert!(off <= 0.02, "{when}: {sum} of {pct:?}");
        }
    }
}

/// Every device has a first line with its values, and none is called normal past a line of its
/// charts.
fn check_heads(verdict: &Verdict, snapshot: &Snapshot, when: &str) {
    let limits = Thresholds::default();
    let views = || verdict.devices.iter().map(|it| it.view);
    let is_once = |one| views().filter(|view| *view == one).count() == 1;
    assert!(views().all(is_once), "{when}");
    for device in &verdict.devices {
        assert!(device.fits(), "{when}: {device:?}");
        let text = english::head(device);
        assert!(!text.contains('{'), "{when}: {text}");
        let is_normal = matches!(
            device.head,
            HeadId::ProcessorNormal
                | HeadId::MemoryNormal
                | HeadId::DiskNormal
                | HeadId::GraphicsNormal
        );
        if !is_normal {
            continue;
        }
        assert_eq!(device.standing, Some(Standing::Normal), "{when}: {text}");
        let share = |value: Option<f32>, signal| {
            let line = limits.line(device.view, signal, snapshot);
            if let (Some(value), Some(Arg::Share(line))) = (value, line) {
                assert!(value < line.get(), "{when}: {text}");
            }
        };
        match device.view {
            PerfView::Cpu => {
                let cpu = snapshot.cpu.get().and_then(|cpu| cpu.total.into_value());
                share(cpu.map(|it| it.get()), SignalId::CpuTotal);
            }
            PerfView::Disk(id) => {
                let mut disks = snapshot.disks.get().into_iter().flatten();
                let disk = disks.find(|disk| disk.id == id).unwrap();
                let active = disk.active.into_value().map(|it| it.get());
                share(active, SignalId::DiskActive);
            }
            _ => {}
        }
    }
}

/// The sentence and all below it have what they need.
fn check_proof(verdict: &Verdict, when: &str) {
    let basis = verdict.basis;
    let certain = match verdict.state {
        VerdictState::Checking => {
            let Some(Basis::Measured { s, of: Some(of) }) = basis else {
                panic!("{when}: {basis:?}");
            };
            assert!(s < of && (of == 10 || of == 20), "{when}: {s} of {of}");
            return assert_eq!(verdict.proof, None, "{when}");
        }
        VerdictState::Calm => {
            assert_eq!((basis, &verdict.proof), (None, &None), "{when}");
            return;
        }
        VerdictState::NotSure(Unsure::Blind | Unsure::Normal) => basis.is_none(),
        VerdictState::NotSure(Unsure::Busy) => {
            matches!(basis, Some(Basis::Measured { of: None, .. }))
        }
        VerdictState::Finding if verdict.early => match basis {
            Some(Basis::Measured { s, of: Some(of) }) => s <= of,
            _ => false,
        },
        VerdictState::Finding => matches!(
            basis,
            Some(Basis::Reported | Basis::Measured { of: None, .. })
        ),
    };
    assert!(certain, "{when}: {basis:?}");
    let Some(proof) = &verdict.proof else {
        panic!("{when}: there is no reason");
    };
    assert!(proof.fits(), "{when}: {proof:?}");
    assert_ne!(
        proof.second,
        verdict.action(),
        "{when}: both buttons do the same"
    );
    check_picture(proof, when);
}

fn check_picture(proof: &Proof, when: &str) {
    if let Picture::Series {
        step_s,
        values,
        now,
        limit,
        ..
    } = &proof.picture
    {
        assert!(*step_s > 0 && values.len() >= 2, "{when}: {values:?}");
        let mut numbers = values.iter().flatten();
        assert!(numbers.all(|value| value.is_finite()), "{when}");
        assert!(values.iter().any(Option::is_some), "{when}");
        if let Some(limit) = limit {
            let kind = std::mem::discriminant(now);
            assert_eq!(kind, std::mem::discriminant(limit), "{when}");
        }
    }
}

fn check_finding(one: &Finding, when: &str) {
    assert!(one.args.fit(one.variant), "{when}: {one:?}");
    assert_eq!(one.variant.rule(), Some(one.rule), "{when}");
    assert!((0. ..=108.).contains(&one.score), "{when}: {}", one.score);
    let named = match one.args.get(ArgName::App) {
        Some(Arg::App { group, .. }) => Some(*group),
        _ => None,
    };
    if named.is_some() {
        let subject = one.subject.map(|subject| subject.group());
        assert_eq!(subject, named, "{when}: {one:?}");
    }
    // The app in the sentence is not one of the others.
    let others = one.evidence.iter().filter_map(|line| match line {
        Evidence::App { group, .. } => Some(*group),
        _ => None,
    });
    assert!(
        others.into_iter().all(|it| Some(it) != named),
        "{when}: {one:?}"
    );
}

/// The page of a device does not call normal what the sentence complains about.
fn check_device(verdict: &Verdict, one: &Finding, when: &str) {
    let is_about = |view: &PerfView| {
        matches!(
            (one.rule, view),
            (RuleId::R01, PerfView::Memory)
                | (RuleId::R02 | RuleId::R04, PerfView::Cpu)
                | (RuleId::R03, PerfView::Disk(_))
                | (RuleId::R08, PerfView::Gpu(_))
                | (RuleId::R09, PerfView::Cpu | PerfView::Disk(_))
                | (RuleId::R11, PerfView::Nic(_))
        )
    };
    let has_device = matches!(
        one.rule,
        RuleId::R01
            | RuleId::R02
            | RuleId::R03
            | RuleId::R04
            | RuleId::R08
            | RuleId::R09
            | RuleId::R11
    ) && !matches!(one.variant, VariantId::CpuOneCore | VariantId::NetOffline);
    let mut devices = verdict.devices.iter().filter(|it| is_about(&it.view));
    let is_over = devices.any(|it| it.standing == Some(Standing::Over));
    assert!(is_over || !has_device, "{when}: {:?}", verdict.devices);
}

fn kind(verdict: &Verdict) -> String {
    let mark = match (verdict.early, verdict.ended) {
        (true, _) => " early",
        (_, true) => " ended",
        _ => "",
    };
    format!("{}{mark}", verdict.variant())
}

/// Everything that a user can read, without the numbers.
fn words(verdict: &Verdict) -> impl PartialEq + use<> {
    let app = |one: &Finding| one.subject.map(|subject| subject.group());
    let also = verdict.also.iter().map(|one| (one.variant, app(one)));
    let basis = verdict.basis.map(|basis| match basis {
        Basis::Measured { of, .. } => (true, of),
        Basis::Reported => (false, None),
    });
    (
        kind(verdict),
        verdict.headline.as_ref().map(|it| (app(it), it.confidence)),
        verdict.action(),
        verdict
            .proof
            .as_ref()
            .map(|proof| (proof.reason, proof.second)),
        basis,
        also.collect::<Vec<_>>(),
    )
}

/// The sentence, why it is true, how sure that is, the button, and the other findings.
fn page(verdict: &Verdict) -> String {
    let button = english::button(verdict).map(|text| format!("[{text}]"));
    let below = [english::reason(verdict), english::how_sure(verdict), button];
    let also = verdict.also.iter();
    let also = also.map(|one| format!("Also: {}", english::say(one.variant, &one.args)));
    let heads = verdict.devices.iter().map(|device| {
        let (view, standing) = (device.view, device.standing);
        format!("  {view:?} {standing:?}: {}", english::head(device))
    });
    let lines = below.into_iter().flatten().chain(also).chain(heads);
    lines.fold(english::sentence(verdict), |page, line| {
        format!("{page}\n{:11}{line}", "")
    })
}
