//! What stands below the main sentence, so that the user can check it: the reason, the note under
//! the button and a picture. And the short title for lists and tips, and the first line on the page
//! of a device.

use super::{ActionId, Arg, ArgName, Args, Finding, SettingsLink, VariantId, Verdict};
use crate::model::{Column, GroupId, Page, PageRef, SignalId, Title};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::fmt;

macro_rules! messages {
    ($(#[$doc:meta])* $type:ident {
        $($(#[$note:meta])* $id:ident $name:literal [$($arg:ident)*],)*
    }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $type {
            $($(#[$note])* #[serde(rename = $name)] $id,)*
        }

        impl $type {
            pub const ALL: &[Self] = &[$(Self::$id),*];

            /// The name of the message in the translations.
            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name),* }
            }

            /// The values in the message.
            pub fn args(self) -> &'static [ArgName] {
                match self { $(Self::$id => &[$(ArgName::$arg),*]),* }
            }
        }

        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.name())
            }
        }
    };
}

messages! {
    /// Why the main sentence is true. One of them is chosen by a test on the values in it, so it
    /// holds in every case in which it is shown. It never names the app, because the sentence does.
    ReasonId {
        /// The finding still holds, but its rule would not report it any more, for some seconds now.
        Easing "why-easing" [],

        MemPaging "why-mem-paging" [Count Limit],
        MemLimit "why-mem-limit" [Limit],
        MemLowGrowing "why-mem-low-growing" [Free Total Limit],
        MemCommit "why-mem-commit" [Size Total],
        MemCommitEvent "why-mem-commit-event" [],
        /// Nobody can close it, so only a restart of the PC gives the memory back.
        MemGrowingService "why-mem-growing-service" [],
        MemGrowing "why-mem-growing" [],

        CpuForeground "why-cpu-foreground" [],
        CpuMost "why-cpu-most" [],
        CpuBusy "why-cpu-busy" [],
        AppUnknown "why-app-unknown" [],
        /// About the busiest logical processor. The next one is about all of them together.
        CpuDriverOne "why-cpu-driver-one" [Pct],
        CpuDriver "why-cpu-driver" [Pct],

        /// Seconds without a finished request.
        DiskSilent "why-disk-silent" [Count],
        DiskWait "why-disk-wait" [Latency Limit],
        DiskLikely "why-disk-likely" [Latency Limit],
        DiskSlow "why-disk-slow" [Drive Limit],
        /// For a disk without a drive letter.
        DiskSlowPlain "why-disk-slow-plain" [Limit],

        ThrottleHeat "why-throttle-heat" [],
        ThrottlePowerBattery "why-throttle-power-battery" [],
        ThrottlePower "why-throttle-power" [],
        /// For a PC without a battery.
        ThrottlePowerDesktop "why-throttle-power-desktop" [],
        ThrottleSaver "why-throttle-saver" [Pct],
        ThrottleSaverOn "why-throttle-saver-on" [],

        UpdateLong "why-update-long" [],
        Update "why-update" [],
        AvScan "why-av-scan" [],
        AvBusy "why-av-busy" [],

        GpuShared "why-gpu-shared" [],
        /// For a PC with more than one graphics card.
        GpuBusyOne "why-gpu-busy-one" [],
        GpuBusy "why-gpu-busy" [],
        GpuMemory "why-gpu-memory" [],

        Startup "why-startup" [],
        Space "why-space" [],
        /// For a drive that has a page file, but not Windows.
        SpaceMemory "why-space-memory" [],

        NetFullService "why-net-full-service" [Speed Limit],
        NetFull "why-net-full" [Speed Limit],
        NetLoss "why-net-loss" [],
        NetOffline "why-net-offline" [],

        HungSeconds "why-hung-seconds" [Count],
        HungMinutes "why-hung-minutes" [Minutes],
        HungHours "why-hung-hours" [Hours],
        HungMany "why-hung-many" [],

        UnsureOver "why-unsure-over" [],
        UnsureCpuOne "why-unsure-cpu-one" [Pct],
        UnsureCpu "why-unsure-cpu" [Pct],
        UnsureDisk "why-unsure-disk" [Pct Latency],
        UnsureMem "why-unsure-mem" [Free Total],
        /// The text also lists the names of those of [`Verdict::CENTRAL`] that are in
        /// [`Verdict::missing`].
        UnsureMissing "why-unsure-missing" [],
        UnsureBack "why-unsure-back" [],
        UnsureSpeed "why-unsure-speed" [Pct],
        UnsureLow "why-unsure-low" [Pct],
        UnsureAlso "why-unsure-also" [],
        UnsureNormal "why-unsure-normal" [],
    }
}

messages! {
    /// What happens after a click on the button.
    NoteId {
        CloseMemory "note-close-memory" [Size],
        CloseProcessor "note-close-processor" [Share],
        Close "note-close" [],
        Reopen "note-reopen" [],
        /// File Explorer is also the taskbar and the desktop.
        HungExplorer "note-hung-explorer" [],
        Hung "note-hung" [],
        HungMany "note-hung-many" [],
        Processes "note-processes" [],
        /// The list is not sorted, because nothing is known to sort it by.
        ProcessesPlain "note-processes-plain" [],
        Startup "note-startup" [],
        SettingsUpdate "note-settings-update" [],
        SettingsMaintenance "note-settings-maintenance" [],
        SettingsScan "note-settings-scan" [],
        SettingsSecurity "note-settings-security" [],
        SettingsSaver "note-settings-saver" [],
        SettingsStorage "note-settings-storage" [],
        SettingsNetwork "note-settings-network" [],
        Cooling "note-cooling" [],
        Record "note-record" [],
    }
}

messages! {
    /// A title without a verb, so that it is right for this moment and for last week.
    ShortId {
        Checking "short-checking" [],
        Calm "short-calm" [],
        Unsure "short-unsure" [],
        NoReading "short-no-reading" [],
        MarkedSlow "short-marked-slow" [],
        Memory "short-memory" [],
        Commit "short-commit" [],
        Growing "short-growing" [],
        Processor "short-processor" [],
        Driver "short-driver" [],
        OneCore "short-one-core" [],
        Disk "short-disk" [],
        DriveBusy "short-drive-busy" [Drive],
        DiskSlow "short-disk-slow" [],
        Heat "short-heat" [],
        Power "short-power" [],
        Saver "short-saver" [],
        Update "short-update" [],
        Restart "short-restart" [],
        Scan "short-scan" [],
        Security "short-security" [],
        Graphics "short-graphics" [],
        GraphicsMemory "short-graphics-memory" [],
        Startup "short-startup" [],
        SpaceLow "short-space-low" [Drive],
        Space "short-space" [Drive],
        Network "short-network" [],
        Loss "short-loss" [],
        Offline "short-offline" [],
        Hung "short-hung" [],
        HungMany "short-hung-many" [],
    }
}

messages! {
    /// The first line on the page of a device. The page adds the name of the device, which is not one
    /// of the values here.
    HeadId {
        ProcessorSlowed "head-processor-slowed" [Pct Limit],
        ProcessorLow "head-processor-low" [Pct],
        ProcessorNormal "head-processor-normal" [Pct],
        Processor "head-processor" [Pct],

        MemoryLow "head-memory-low" [Free Total],
        MemoryCommit "head-memory-commit" [Size Total],
        MemoryNormal "head-memory-normal" [Free Total],
        Memory "head-memory" [Free Total],

        DiskSilent "head-disk-silent" [Count],
        DiskPlain "head-disk-plain" [Pct],
        DiskFast "head-disk-fast" [Pct Latency],
        DiskNormal "head-disk-normal" [Pct],
        Disk "head-disk" [Pct Latency],

        NetworkFull "head-network-full" [Speed Limit],
        NetworkLoss "head-network-loss" [Pct],
        Network "head-network" [Down Up],

        GraphicsMemory "head-graphics-memory" [Size Total],
        GraphicsNormal "head-graphics-normal" [Pct],
        Graphics "head-graphics" [Pct],
    }
}

/// How the main sentence was measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Basis {
    Measured {
        /// For how many seconds until now.
        s: u32,
        /// How many are needed. `None`: it has been long enough, or there is no such number.
        of: Option<u32>,
    },
    /// Windows says so. There was nothing to measure over time.
    Reported,
}

/// Why the main sentence is true.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proof {
    pub reason: ReasonId,
    pub args: Args,
    /// A quiet link below the button. It leads somewhere else than the button.
    pub second: Option<ActionId>,
    pub picture: Picture,
}

impl Proof {
    /// Whether these are exactly the values that the reason needs, each of the right kind.
    pub fn fits(&self) -> bool {
        self.args.are(self.reason.args())
    }
}

/// Its values are from the same moment as those of the sentence, so both show the same numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Picture {
    None,
    /// The apps side by side, by what they use of one thing.
    Apps {
        by: Column,
        /// At most 12: first the lit one, then the largest first.
        bars: Vec<Bar>,
        /// All other apps together.
        others: Option<Arg>,
        /// What is in use, but by no app. `None`: it cannot be computed.
        no_app: Option<Arg>,
        /// What is left. Only for memory.
        free: Option<Arg>,
    },
    /// One reading over time.
    Series {
        signal: SignalId,
        /// Seconds from one value to the next.
        step_s: u32,
        /// The oldest one first, in the unit of `now`. They cover the whole span. `None` is a moment
        /// without a reading, also one before the first reading.
        values: Vec<Option<f32>>,
        now: Arg,
        /// The line from which it counts.
        limit: Option<Arg>,
    },
    /// What is there, and what would be good.
    Pair {
        now: Arg,
        good: Arg,
    },
    /// How much of a whole is in use.
    Full {
        now: Arg,
        total: Arg,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    /// Windows Update can work in several groups at once. Everybody else is one group.
    pub groups: SmallVec<[GroupId; 4]>,
    pub name: BarName,
    pub value: Arg,
    /// The sentence is about it.
    pub lit: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarName {
    App(Title),
    /// The message `title-windows-update`.
    WindowsUpdate,
    /// The message `title-windows-security`.
    WindowsSecurity,
}

impl Verdict {
    /// What the button of [`Self::action`] does, in one more line with its values. There is none
    /// once the finding has ended.
    pub fn note(&self) -> Option<(NoteId, Args)> {
        if self.ended {
            return None;
        }
        let variant = self.variant();
        let id = match self.action()? {
            ActionId::AskToClose => return Some(self.note_of_closing()),
            ActionId::AskToReopen => NoteId::Reopen,
            ActionId::OpenPage(PageRef { page, sort, .. }) => match page {
                Page::Processes => match variant {
                    VariantId::HungNamed if self.is_about_file_explorer() => NoteId::HungExplorer,
                    VariantId::HungNamed => NoteId::Hung,
                    VariantId::HungMany => NoteId::HungMany,
                    _ if sort.is_some() => NoteId::Processes,
                    _ => NoteId::ProcessesPlain,
                },
                Page::Startup => NoteId::Startup,
                _ => return None,
            },
            ActionId::OpenSettings(link) => match link {
                SettingsLink::WindowsUpdate => match variant {
                    VariantId::UpdateMaintenance | VariantId::UpdateMaintenanceDisk => {
                        NoteId::SettingsMaintenance
                    }
                    _ => NoteId::SettingsUpdate,
                },
                SettingsLink::WindowsSecurity => match variant {
                    VariantId::AvScan | VariantId::AvScanDisk | VariantId::AvScanPlain => {
                        NoteId::SettingsScan
                    }
                    _ => NoteId::SettingsSecurity,
                },
                SettingsLink::BatterySaver | SettingsLink::PowerSleep => NoteId::SettingsSaver,
                SettingsLink::StorageSense => NoteId::SettingsStorage,
                SettingsLink::NetworkStatus => NoteId::SettingsNetwork,
            },
            ActionId::CoolingHelp => NoteId::Cooling,
            ActionId::RecordMinute => NoteId::Record,
            ActionId::AboutService | ActionId::StillSlow => return None,
        };
        Some((id, Args::default()))
    }

    fn note_of_closing(&self) -> (NoteId, Args) {
        match self.headline.as_ref().and_then(Finding::freed_by_closing) {
            Some(size @ Arg::Bytes(_)) => {
                (NoteId::CloseMemory, Args::from([(ArgName::Size, size)]))
            }
            Some(share) => (
                NoteId::CloseProcessor,
                Args::from([(ArgName::Share, share)]),
            ),
            None => (NoteId::Close, Args::default()),
        }
    }

    fn is_about_file_explorer(&self) -> bool {
        let headline = self.headline.as_ref();
        let app = headline.and_then(|found| found.args.get(ArgName::App));
        matches!(app, Some(Arg::App { key, .. }) if key.as_str().ends_with("/explorer.exe"))
    }

    /// The title of the main sentence in lists and tips.
    pub fn short(&self) -> ShortId {
        self.variant().short()
    }
}

impl Finding {
    /// About how much comes back when the app of the sentence closes: memory or a part of the
    /// processor. It is the number in the sentence.
    fn freed_by_closing(&self) -> Option<Arg> {
        let name = match self.variant {
            VariantId::MemLowNamed => ArgName::Size,
            VariantId::CpuNamed => ArgName::Share,
            _ => return None,
        };
        self.args.get(name).cloned()
    }
}

impl VariantId {
    /// The title of this sentence in lists and tips, also for one from the history.
    pub fn short(self) -> ShortId {
        match self {
            Self::Checking => ShortId::Checking,
            Self::Calm | Self::CalmWithNote => ShortId::Calm,
            Self::UnsureBusy => ShortId::Unsure,
            Self::UnsureMissing | Self::UnsureBack => ShortId::NoReading,
            Self::UnsureNormal => ShortId::MarkedSlow,
            Self::MemLowNamed | Self::MemLowGrowing | Self::MemLow => ShortId::Memory,
            Self::MemCommit | Self::MemCommitEvent => ShortId::Commit,
            Self::CpuNamed | Self::CpuForeground | Self::CpuMany | Self::CpuBusy => {
                ShortId::Processor
            }
            Self::CpuDriver => ShortId::Driver,
            Self::CpuOneCore => ShortId::OneCore,
            Self::DiskBusyNamed | Self::DiskBusyLikely | Self::DiskBusy => ShortId::Disk,
            Self::DiskBusyOther => ShortId::DriveBusy,
            Self::DiskSlow | Self::DiskSilent => ShortId::DiskSlow,
            Self::ThrottleHeat => ShortId::Heat,
            Self::ThrottlePower => ShortId::Power,
            Self::ThrottleSaver => ShortId::Saver,
            Self::UpdateInstalling
            | Self::UpdateInstallingDisk
            | Self::UpdateMaintenance
            | Self::UpdateMaintenanceDisk
            | Self::UpdateRunning => ShortId::Update,
            Self::UpdateRestart => ShortId::Restart,
            Self::AvScan | Self::AvScanDisk | Self::AvScanPlain => ShortId::Scan,
            Self::AvBusy => ShortId::Security,
            Self::MemGrowingMinutes | Self::MemGrowingHours => ShortId::Growing,
            Self::GpuBusy | Self::GpuBusyGeneric | Self::GpuOwn => ShortId::Graphics,
            Self::GpuMemory => ShortId::GraphicsMemory,
            Self::StartupBusy => ShortId::Startup,
            Self::SpaceLow => ShortId::SpaceLow,
            Self::SpaceCritical => ShortId::Space,
            Self::NetFull | Self::NetFullNamed => ShortId::Network,
            Self::NetLoss => ShortId::Loss,
            Self::NetOffline => ShortId::Offline,
            Self::HungNamed => ShortId::Hung,
            Self::HungMany => ShortId::HungMany,
        }
    }
}

#[cfg(test)]
mod texts;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{AppKey, GroupId, Mono, PageRef, Ratio, Title},
        rules::{Confidence, Slot, Unsure, VerdictState},
    };
    use std::collections::{BTreeSet, HashMap, HashSet};

    fn verdict(variant: VariantId, args: Args, action: ActionId) -> Verdict {
        Verdict {
            state: VerdictState::Finding,
            headline: Some(Finding {
                rule: variant.rule().unwrap(),
                variant,
                args,
                subject: None,
                evidence: SmallVec::new(),
                score: 40.,
                confidence: Confidence::High,
                slot: Slot::Headline,
                action: Some(action),
                since: Mono(1),
            }),
            ..Verdict::checking()
        }
    }

    fn open(page: Page) -> ActionId {
        ActionId::OpenPage(PageRef {
            page,
            sort: None,
            select: None,
        })
    }

    #[test]
    fn json_and_the_translations_use_the_same_names() {
        fn check<T: Copy + Serialize>(all: &[T], name: fn(T) -> &'static str, start: &str) {
            let names: HashSet<_> = all.iter().map(|id| name(*id)).collect();
            assert_eq!(names.len(), all.len());
            for id in all {
                assert!(name(*id).starts_with(start), "{}", name(*id));
                let json = serde_json::to_string(id).unwrap();
                assert_eq!(json, format!("\"{}\"", name(*id)));
            }
        }
        check(ReasonId::ALL, ReasonId::name, "why-");
        check(NoteId::ALL, NoteId::name, "note-");
        check(ShortId::ALL, ShortId::name, "short-");
        check(HeadId::ALL, HeadId::name, "head-");
    }

    #[test]
    fn every_message_takes_the_values_that_its_text_uses() {
        type Message = (&'static str, &'static [ArgName]);
        let reasons = ReasonId::ALL.iter().map(|id| (id.name(), id.args()));
        let notes = NoteId::ALL.iter().map(|id| (id.name(), id.args()));
        let titles = ShortId::ALL.iter().map(|id| (id.name(), id.args()));
        let heads = HeadId::ALL.iter().map(|id| (id.name(), id.args()));
        let messages: Vec<Message> = reasons.chain(notes).chain(titles).chain(heads).collect();

        let texts: HashMap<_, _> = texts::ENGLISH.iter().copied().collect();
        assert_eq!(texts.len(), texts::ENGLISH.len());
        assert_eq!(texts.len(), messages.len(), "a text without an identifier");
        for (name, args) in messages {
            let text = texts[name];
            let used: BTreeSet<_> = text
                .split("{ $")
                .skip(1)
                .map(|rest| rest.split_once(" }").unwrap().0)
                .collect();
            let mut given: BTreeSet<_> = args.iter().map(|arg| arg.name()).collect();
            // What the engine does not give: i18n or the page adds it.
            given.extend(match name {
                "why-unsure-missing" => Some("names"),
                _ if name.starts_with("head-disk") => Some("drive"),
                _ if name.starts_with("head-network") => Some("name"),
                _ if name.starts_with("head-graphics") => Some("name"),
                _ => None,
            });
            assert_eq!(used, given, "{name}: {text}");
        }
    }

    #[test]
    fn the_text_below_the_sentence_never_needs_the_name_of_the_app() {
        let reasons = ReasonId::ALL.iter().map(|id| id.args());
        let notes = NoteId::ALL.iter().map(|id| id.args());
        for args in reasons.chain(notes) {
            assert!(!args.contains(&ArgName::App));
        }
    }

    #[test]
    fn a_short_title_finds_its_values_in_the_sentence() {
        for variant in VariantId::ALL {
            let short = variant.short();
            for arg in short.args() {
                assert!(variant.args().contains(arg), "{variant}: {short}");
            }
        }
        let used: HashSet<_> = VariantId::ALL.iter().map(|it| it.short()).collect();
        assert_eq!(used.len(), ShortId::ALL.len());
    }

    fn app(file: &str) -> (ArgName, Arg) {
        let app = Arg::App {
            group: GroupId(3),
            key: AppKey::of_program(Some("Contoso"), file),
            title: Title::Name("A".into()),
        };
        (ArgName::App, app)
    }

    #[test]
    fn the_note_says_what_closing_the_app_gives_back() {
        let size = || (ArgName::Size, Arg::Bytes(3200));
        let share = || (ArgName::Share, Arg::Share(Ratio::FULL));
        let low = Args::from([
            (ArgName::Free, Arg::Bytes(600)),
            (ArgName::Total, Arg::Bytes(8000)),
            app("a.exe"),
            size(),
        ]);
        let mut found = verdict(VariantId::MemLowNamed, low, ActionId::AskToClose);
        let expected = (NoteId::CloseMemory, Args::from([size()]));
        assert_eq!(found.note(), Some(expected));
        found.ended = true;
        assert_eq!(found.note(), None);

        let busy = Args::from([app("a.exe"), share(), (ArgName::Pct, share().1)]);
        let note = verdict(VariantId::CpuNamed, busy, ActionId::AskToClose).note();
        assert_eq!(note, Some((NoteId::CloseProcessor, Args::from([share()]))));

        // Nobody knows how much of this comes back.
        let grown = Args::from([
            app("a.exe"),
            (ArgName::From, Arg::Bytes(600)),
            (ArgName::To, Arg::Bytes(3800)),
        ]);
        let note = verdict(VariantId::MemLowGrowing, grown, ActionId::AskToClose).note();
        assert_eq!(note, Some((NoteId::Close, Args::default())));
    }

    #[test]
    fn the_note_belongs_to_the_button() {
        let sorted = ActionId::OpenPage(PageRef {
            page: Page::Processes,
            sort: Some(Column::Disk),
            select: None,
        });
        let plain = open(Page::Processes);
        let settings = ActionId::OpenSettings;
        use SettingsLink as Link;
        use VariantId as V;
        for (variant, action, expected) in [
            (
                V::MemGrowingHours,
                ActionId::AskToReopen,
                Some(NoteId::Reopen),
            ),
            (V::HungMany, plain, Some(NoteId::HungMany)),
            (V::DiskBusy, sorted, Some(NoteId::Processes)),
            (V::DiskBusy, plain, Some(NoteId::ProcessesPlain)),
            (V::MemLow, open(Page::MemoryMap), None),
            (
                V::UpdateRunning,
                settings(Link::WindowsUpdate),
                Some(NoteId::SettingsUpdate),
            ),
            (
                V::UpdateMaintenanceDisk,
                settings(Link::WindowsUpdate),
                Some(NoteId::SettingsMaintenance),
            ),
            (
                V::AvScanPlain,
                settings(Link::WindowsSecurity),
                Some(NoteId::SettingsScan),
            ),
            (
                V::AvBusy,
                settings(Link::WindowsSecurity),
                Some(NoteId::SettingsSecurity),
            ),
            (
                V::ThrottlePower,
                settings(Link::PowerSleep),
                Some(NoteId::SettingsSaver),
            ),
            (
                V::SpaceCritical,
                settings(Link::StorageSense),
                Some(NoteId::SettingsStorage),
            ),
            (
                V::ThrottleHeat,
                ActionId::CoolingHelp,
                Some(NoteId::Cooling),
            ),
        ] {
            let note = verdict(variant, Args::default(), action).note();
            if let Some((id, args)) = &note {
                assert!(args.are(id.args()), "{id}");
            }
            assert_eq!(note.map(|(id, _)| id), expected, "{variant}");
        }

        assert_eq!(Verdict::checking().note(), None);
        let unsure = Verdict {
            state: VerdictState::NotSure(Unsure::Normal),
            ..Verdict::checking()
        };
        assert_eq!(unsure.note(), Some((NoteId::Record, Args::default())));
        assert_eq!(unsure.short(), ShortId::MarkedSlow);
    }

    #[test]
    fn the_note_warns_before_the_taskbar_is_ended() {
        let note = |file| {
            let hung = Args::from([app(file)]);
            let found = verdict(VariantId::HungNamed, hung, open(Page::Processes));
            found.note().map(|(id, _)| id)
        };
        assert_eq!(note("Explorer.EXE"), Some(NoteId::HungExplorer));
        assert_eq!(note("iexplorer.exe"), Some(NoteId::Hung));
    }

    #[test]
    fn a_reason_takes_only_its_own_values() {
        let mut proof = Proof {
            reason: ReasonId::DiskWait,
            args: Args::from([
                (ArgName::Latency, Arg::Latency(31.)),
                (ArgName::Limit, Arg::Latency(10.)),
            ]),
            second: None,
            picture: Picture::None,
        };
        assert!(proof.fits());
        proof.reason = ReasonId::DiskSlowPlain;
        assert!(!proof.fits());
        proof.args = Args::from([(ArgName::Limit, Arg::Count(10))]);
        assert!(!proof.fits());
    }
}
