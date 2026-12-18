//! What the rules say.

use super::{ArgName, Basis, Device, Proof, RuleId, Subject, VariantId};
use crate::model::{
    AppKey, GroupId, Mono, Page, PageRef, ProcId, Ratio, SignalId, SignalSet, Title,
};
use arrayvec::ArrayVec;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub state: VerdictState,
    /// The headline has not been true for long enough yet to be sure.
    pub early: bool,
    /// What the headline says was true until a moment ago: for 5 seconds now, the means of the last
    /// 5 seconds were inside its limits. The sentence and all below it keep what they showed before
    /// that.
    pub ended: bool,
    /// There is one exactly in the state [`VerdictState::Finding`].
    pub headline: Option<Finding>,
    /// `None` in the state [`VerdictState::Calm`], when readings are missing, and when only the
    /// user says that the PC is slow.
    pub basis: Option<Basis>,
    /// There is one in the states [`VerdictState::Finding`] and [`VerdictState::NotSure`].
    pub proof: Option<Proof>,
    /// Less important findings of other rules, the most important one first.
    pub also: ArrayVec<Finding, 2>,
    /// Readings that a rule wanted and that failed, or that Windows refuses or does not have. One
    /// that only waits, or that needs the service, is not in here, because nothing is wrong. But in
    /// the state [`VerdictState::NotSure`] each of [`Self::CENTRAL`] without a value is in here,
    /// whatever the reason is.
    pub missing: Vec<SignalId>,
    /// The processor, the memory, and every disk, network adapter and graphics card, if it has a
    /// reading now.
    pub devices: Vec<Device>,
}

impl Verdict {
    /// Without one of these nobody can say how the PC is.
    pub const CENTRAL: [SignalId; 3] = [
        SignalId::CpuTotal,
        SignalId::MemAvailable,
        SignalId::DiskActive,
    ];

    /// Nothing is known yet.
    pub fn checking() -> Self {
        Self {
            state: VerdictState::Checking,
            early: false,
            ended: false,
            headline: None,
            basis: Some(Basis::Measured { s: 0, of: Some(10) }),
            proof: None,
            also: ArrayVec::new(),
            missing: Vec::new(),
            devices: Vec::new(),
        }
    }

    /// The main sentence.
    pub fn variant(&self) -> VariantId {
        match (self.state, &self.headline) {
            (VerdictState::Finding, Some(headline)) => headline.variant,
            (VerdictState::Calm, _) if self.also.is_empty() => VariantId::Calm,
            (VerdictState::Calm, _) => VariantId::CalmWithNote,
            (VerdictState::NotSure(Unsure::Blind), _) if self.central_missing() == 0 => {
                VariantId::UnsureBack
            }
            (VerdictState::NotSure(Unsure::Blind), _) => VariantId::UnsureMissing,
            (VerdictState::NotSure(Unsure::Busy), _) => VariantId::UnsureBusy,
            (VerdictState::NotSure(Unsure::Normal), _) => VariantId::UnsureNormal,
            (VerdictState::Checking | VerdictState::Finding, _) => VariantId::Checking,
        }
    }

    /// The values of the main sentence.
    pub fn args(&self) -> Args {
        match (self.state, &self.headline) {
            (VerdictState::Finding, Some(headline)) => headline.args.clone(),
            (VerdictState::NotSure(Unsure::Blind), _) => match self.central_missing() {
                0 => Args::default(),
                count => Args::from([(ArgName::Count, Arg::Count(count))]),
            },
            _ => Args::default(),
        }
    }

    /// Other readings can be missing too, but that is no reason to be unsure.
    fn central_missing(&self) -> u32 {
        let central = Self::CENTRAL.iter();
        central.filter(|id| self.missing.contains(id)).count() as u32
    }

    /// The button beside the main sentence. Once the finding has ended, it does not offer to close
    /// an app any more.
    pub fn action(&self) -> Option<ActionId> {
        match self.state {
            VerdictState::Checking => None,
            VerdictState::Calm => Some(ActionId::StillSlow),
            VerdictState::Finding => match self.headline.as_ref()?.action? {
                ActionId::AskToClose | ActionId::AskToReopen if self.ended => None,
                action => Some(action),
            },
            VerdictState::NotSure(_) => Some(ActionId::RecordMinute),
        }
    }

    /// The readings that give these findings the name of an app and that are not read all the time.
    /// While the verdict is on a screen they go on, so that the name stays.
    pub fn names_from(&self) -> SignalSet {
        self.headline
            .iter()
            .chain(&self.also)
            .filter_map(|finding| match finding.rule {
                RuleId::R03 => Some(SignalId::ProcDisk),
                RuleId::R08 => Some(SignalId::ProcGpu),
                RuleId::R11 => Some(SignalId::ProcNet),
                _ => None,
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VerdictState {
    /// Too little has been measured yet.
    Checking,
    Calm,
    Finding,
    NotSure(Unsure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unsure {
    /// Important readings are missing, or were until a moment ago.
    Blind,
    /// The PC is busy, but no rule knows why.
    Busy,
    /// The user says that the PC feels slow, and everything looks normal.
    Normal,
}

/// Something that a rule found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub rule: RuleId,
    pub variant: VariantId,
    pub args: Args,
    /// The app that the sentence is about.
    pub subject: Option<Subject>,
    /// The measurements behind it, for those who want to know more.
    pub evidence: SmallVec<[Evidence; 6]>,
    /// How much it matters. It is computed in whole tenths.
    pub score: f32,
    pub confidence: Confidence,
    /// The best place that it may take.
    pub slot: Slot,
    pub action: Option<ActionId>,
    pub since: Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Confidence {
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slot {
    Headline,
    Also,
}

/// The values of one sentence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Args(BTreeMap<ArgName, Arg>);

impl Args {
    pub fn get(&self, name: ArgName) -> Option<&Arg> {
        self.0.get(&name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (ArgName, &Arg)> {
        self.0.iter().map(|(name, arg)| (*name, arg))
    }

    /// Only the numbers. The history keeps the app in a place of its own, where it can be deleted.
    pub fn without_app(mut self) -> Self {
        self.0.retain(|_, arg| !matches!(arg, Arg::App { .. }));
        self
    }

    /// Whether these are exactly the values that the sentence needs, each of the right kind.
    pub fn fit(&self, variant: VariantId) -> bool {
        self.are(variant.args())
    }

    pub(super) fn are(&self, names: &[ArgName]) -> bool {
        names.len() == self.0.len()
            && names
                .iter()
                .all(|name| self.get(*name).is_some_and(|arg| arg.fits(*name)))
    }
}

impl FromIterator<(ArgName, Arg)> for Args {
    fn from_iter<I: IntoIterator<Item = (ArgName, Arg)>>(args: I) -> Self {
        Self(args.into_iter().collect())
    }
}

impl<const N: usize> From<[(ArgName, Arg); N]> for Args {
    fn from(args: [(ArgName, Arg); N]) -> Self {
        Self(args.into())
    }
}

/// One value of a sentence. The unit and the form in the language of the user come later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Arg {
    App {
        group: GroupId,
        key: AppKey,
        title: Title,
    },
    Drive(char),
    Bytes(u64),
    /// Bytes per second.
    Speed(f32),
    /// Bits per second, as Windows shows the speed of a network.
    Bits(f32),
    Share(Ratio),
    /// Milliseconds.
    Latency(f32),
    Count(u32),
    Minutes(u32),
    Hours(u32),
}

impl Arg {
    fn fits(&self, name: ArgName) -> bool {
        let can_limit = matches!(
            self,
            Self::Bytes(_) | Self::Speed(_) | Self::Bits(_) | Self::Share(_) | Self::Latency(_)
        );
        if name == ArgName::Limit {
            return can_limit;
        }
        match self {
            Self::App { .. } => name == ArgName::App,
            Self::Drive(_) => name == ArgName::Drive,
            Self::Bytes(_) => matches!(
                name,
                ArgName::Free | ArgName::From | ArgName::Size | ArgName::To | ArgName::Total
            ),
            Self::Speed(_) => name == ArgName::Speed,
            Self::Bits(_) => matches!(name, ArgName::Down | ArgName::Speed | ArgName::Up),
            Self::Share(_) => matches!(name, ArgName::Pct | ArgName::Share),
            Self::Latency(_) => name == ArgName::Latency,
            Self::Count(_) => name == ArgName::Count,
            Self::Minutes(_) => name == ArgName::Minutes,
            Self::Hours(_) => name == ArgName::Hours,
        }
    }
}

/// One line of the table that opens below the sentence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Evidence {
    /// A reading beyond a limit.
    Limit {
        signal: SignalId,
        value: Arg,
        limit: Arg,
        /// For how many seconds.
        held_s: u32,
    },
    /// Another app that has to do with it.
    App {
        group: GroupId,
        title: Title,
        value: Arg,
    },
    /// The process that matters most in an app with several.
    Process { id: ProcId, name: Arc<str> },
}

/// What the user can do with one click. Nothing happens without the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActionId {
    /// Ask the app of the finding to close. It can still ask to save a file first.
    AskToClose,
    /// The same, for an app that is worth starting again.
    AskToReopen,
    OpenPage(PageRef),
    OpenSettings(SettingsLink),
    /// What the optional service adds, and how to install it.
    AboutService,
    CoolingHelp,
    /// Keep one minute in full detail, on this PC only.
    RecordMinute,
    /// The user does not agree that everything is fine.
    StillSlow,
}

impl ActionId {
    /// The name of the message on the button. [`Self::AskToClose`] and [`Self::AskToReopen`] need
    /// the value [`ArgName::App`].
    pub fn label(self) -> &'static str {
        match self {
            Self::AskToClose | Self::AskToReopen => "action-ask-close",
            Self::OpenPage(link) => match link.page {
                Page::MemoryMap => "action-show-memory",
                Page::Details => "action-show-details",
                Page::Performance(_) => "action-show-performance",
                Page::Startup => "action-show-startup",
                Page::Processes if link.select.is_some() => "action-show-app",
                _ => "action-show-processes",
            },
            Self::OpenSettings(SettingsLink::WindowsSecurity) => "action-open-security",
            Self::OpenSettings(_) => "action-open-settings",
            Self::AboutService => "action-about-service",
            Self::CoolingHelp => "action-cooling-help",
            Self::RecordMinute => "action-record",
            Self::StillSlow => "action-feels-slow",
        }
    }
}

/// A page of the settings of Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingsLink {
    WindowsUpdate,
    WindowsSecurity,
    BatterySaver,
    PowerSleep,
    StorageSense,
    NetworkStatus,
}

impl SettingsLink {
    pub fn uri(self) -> &'static str {
        match self {
            Self::WindowsUpdate => "ms-settings:windowsupdate",
            Self::WindowsSecurity => "ms-settings:windowsdefender",
            Self::BatterySaver => "ms-settings:batterysaver",
            Self::PowerSleep => "ms-settings:powersleep",
            Self::StorageSense => "ms-settings:storagesense",
            Self::NetworkStatus => "ms-settings:network-status",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RowRef;

    fn finding(rule: RuleId, variant: VariantId, args: Args) -> Finding {
        Finding {
            rule,
            variant,
            args,
            subject: None,
            evidence: SmallVec::new(),
            score: 40.,
            confidence: Confidence::High,
            slot: Slot::Headline,
            action: Some(ActionId::CoolingHelp),
            since: Mono(1),
        }
    }

    fn app() -> Arg {
        Arg::App {
            group: GroupId(3),
            key: AppKey::of_program(None, "a.exe"),
            title: Title::Name("A".into()),
        }
    }

    #[test]
    fn every_state_has_its_sentence_and_its_button() {
        let note = finding(
            RuleId::R10,
            VariantId::SpaceLow,
            Args::from([
                (ArgName::Drive, Arg::Drive('C')),
                (ArgName::Free, Arg::Bytes(1)),
                (ArgName::Total, Arg::Bytes(2)),
            ]),
        );
        let heat = finding(
            RuleId::R04,
            VariantId::ThrottleHeat,
            Args::from([(ArgName::Pct, Arg::Share(Ratio::FULL))]),
        );
        let checking = Verdict::checking();
        let calm = Verdict {
            state: VerdictState::Calm,
            ..checking.clone()
        };
        let calm_with_note = Verdict {
            also: [note].into_iter().collect(),
            ..calm.clone()
        };
        let found = Verdict {
            state: VerdictState::Finding,
            headline: Some(heat),
            ..checking.clone()
        };
        let blind = Verdict {
            state: VerdictState::NotSure(Unsure::Blind),
            missing: vec![SignalId::CpuTotal, SignalId::DiskActive],
            ..checking.clone()
        };
        // The state stays for some seconds after the last reading has come back.
        let back = Verdict {
            missing: vec![SignalId::WinHung],
            ..blind.clone()
        };
        let expected = [
            (checking, VariantId::Checking, None),
            (calm, VariantId::Calm, Some(ActionId::StillSlow)),
            (
                calm_with_note,
                VariantId::CalmWithNote,
                Some(ActionId::StillSlow),
            ),
            (found, VariantId::ThrottleHeat, Some(ActionId::CoolingHelp)),
            (
                blind,
                VariantId::UnsureMissing,
                Some(ActionId::RecordMinute),
            ),
            (back, VariantId::UnsureBack, Some(ActionId::RecordMinute)),
        ];
        for (verdict, variant, action) in expected {
            assert_eq!((verdict.variant(), verdict.action()), (variant, action));
            assert!(verdict.args().fit(variant), "{variant}");
        }
    }

    #[test]
    fn nobody_is_asked_to_close_an_app_after_the_end() {
        let page = ActionId::OpenPage(PageRef {
            page: Page::Processes,
            sort: None,
            select: None,
        });
        for (action, after) in [
            (ActionId::AskToClose, None),
            (ActionId::AskToReopen, None),
            (page, Some(page)),
        ] {
            let mut headline = finding(RuleId::R02, VariantId::CpuNamed, Args::default());
            headline.action = Some(action);
            let mut verdict = Verdict {
                state: VerdictState::Finding,
                headline: Some(headline),
                ..Verdict::checking()
            };
            assert_eq!(verdict.action(), Some(action));
            verdict.ended = true;
            assert_eq!(verdict.action(), after);
        }
    }

    #[test]
    fn the_button_says_what_it_opens() {
        let label = |page, select| {
            let sort = None;
            ActionId::OpenPage(PageRef { page, sort, select }).label()
        };
        let app = Some(RowRef::App(GroupId(3)));
        assert_eq!(label(Page::Processes, None), "action-show-processes");
        assert_eq!(label(Page::Processes, app), "action-show-app");
        assert_eq!(label(Page::Details, app), "action-show-details");
    }

    #[test]
    fn the_sentence_counts_only_the_readings_that_matter_for_it() {
        let count = |missing: &[SignalId]| {
            let verdict = Verdict {
                state: VerdictState::NotSure(Unsure::Blind),
                missing: missing.to_vec(),
                ..Verdict::checking()
            };
            verdict.args().get(ArgName::Count).cloned()
        };
        use SignalId::{CpuInterrupts, CpuTotal, DiskActive, WinHung};
        assert_eq!(
            count(&[CpuTotal, CpuInterrupts, WinHung]),
            Some(Arg::Count(1))
        );
        assert_eq!(count(&[CpuTotal, DiskActive]), Some(Arg::Count(2)));
        // It never says "0 readings".
        assert_eq!(count(&[WinHung]), None);
    }

    #[test]
    fn only_complete_values_of_the_right_kind_fit_a_sentence() {
        let share = || (ArgName::Share, Arg::Share(Ratio::FULL));
        let good = Args::from([(ArgName::App, app()), share()]);
        assert!(good.fit(VariantId::CpuForeground));
        assert!(!good.fit(VariantId::CpuNamed));
        assert!(!Args::from([share()]).fit(VariantId::CpuForeground));
        let wrong = Args::from([(ArgName::App, app()), (ArgName::Share, Arg::Count(1))]);
        assert!(!wrong.fit(VariantId::CpuForeground));
        assert_eq!(good.without_app(), Args::from([share()]));
    }

    #[test]
    fn values_have_their_names_in_json() {
        let args = Args::from([(ArgName::Drive, Arg::Drive('D'))]);
        let json = serde_json::to_string(&args).unwrap();
        assert_eq!(json, r#"{"drive":{"Drive":"D"}}"#);
        assert_eq!(serde_json::from_str::<Args>(&json).unwrap(), args);
    }

    #[test]
    fn expensive_readings_go_on_only_for_findings_that_use_them() {
        let mut verdict = Verdict {
            state: VerdictState::Finding,
            headline: Some(finding(
                RuleId::R08,
                VariantId::GpuBusyGeneric,
                Args::default(),
            )),
            ..Verdict::checking()
        };
        let gpu = SignalSet::of(&[SignalId::ProcGpu]);
        assert_eq!(verdict.names_from(), gpu);
        verdict
            .also
            .push(finding(RuleId::R11, VariantId::NetFull, Args::default()));
        assert_eq!(verdict.names_from(), gpu.with(SignalId::ProcNet));
        verdict.headline = None;
        verdict.also.clear();
        assert!(verdict.names_from().is_empty());
    }
}
