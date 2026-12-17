//! The parts of Windows that are no services in a host process.

use super::{Habit, SYSTEM32, habit};
use crate::model::ProcClass;

#[derive(Clone, Copy, Debug)]
pub(in super::super) struct SystemPart {
    pub(in super::super) file: &'static str,
    pub(in super::super) args: &'static str,
    pub(in super::super) about: &'static str,
    pub(in super::super) folder: &'static str,
    /// The family name, for parts that come as a package.
    pub(in super::super) package: Option<&'static str>,
    pub(in super::super) class: ProcClass,
    pub(in super::super) side: Side,
    /// The file or the service that starts it. Empty: it has ended since.
    pub(in super::super) parent: &'static str,
    pub(in super::super) times: u16,
    pub(in super::super) mib: u16,
    pub(in super::super) threads: u16,
    pub(in super::super) handles: u16,
    pub(in super::super) priority: i8,
    pub(in super::super) habit: Habit,
    /// Windows stops when it ends.
    pub(in super::super) critical: bool,
    /// It tells nobody about itself.
    pub(in super::super) protected: bool,
    /// Windows stops it while nobody looks at it.
    pub(in super::super) sleeps: bool,
    pub(in super::super) from_build: u32,
    pub(in super::super) runs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Side {
    /// For everybody, in session 0.
    Windows,
    /// In every session, but it belongs to Windows.
    Session,
    /// In every session, as the person who is signed in.
    Person,
}

const fn windows(file: &'static str, about: &'static str, parent: &'static str) -> SystemPart {
    SystemPart {
        file,
        args: "",
        about,
        folder: SYSTEM32,
        package: None,
        class: ProcClass::Program,
        side: Side::Windows,
        parent,
        times: 1,
        mib: 4,
        threads: 6,
        handles: 190,
        priority: 8,
        habit: habit(1, 10, 0, 0, 0),
        critical: false,
        protected: false,
        sleeps: false,
        from_build: 0,
        runs: true,
    }
}

const fn session(file: &'static str, about: &'static str, parent: &'static str) -> SystemPart {
    let mut part = windows(file, about, parent);
    part.side = Side::Session;
    part
}

const fn person(file: &'static str, about: &'static str, parent: &'static str) -> SystemPart {
    let mut part = windows(file, about, parent);
    part.side = Side::Person;
    part
}

impl SystemPart {
    const fn size(mut self, mib: u16, threads: u16, handles: u16) -> Self {
        self.mib = mib;
        self.threads = threads;
        self.handles = handles;
        self
    }

    const fn class(mut self, class: ProcClass) -> Self {
        self.class = class;
        self
    }

    const fn habit(mut self, habit: Habit) -> Self {
        self.habit = habit;
        self
    }

    /// In the folder of Windows, not in the system folder.
    const fn folder(mut self, folder: &'static str) -> Self {
        self.folder = folder;
        self
    }

    const fn package(mut self, family: &'static str, folder: &'static str) -> Self {
        self.package = Some(family);
        self.folder = folder;
        self
    }

    const fn priority(mut self, priority: i8) -> Self {
        self.priority = priority;
        self
    }

    const fn critical(mut self) -> Self {
        self.critical = true;
        self
    }

    const fn protected(mut self) -> Self {
        self.protected = true;
        self
    }

    const fn sleeps(mut self) -> Self {
        self.sleeps = true;
        self
    }

    const fn times(mut self, times: u16) -> Self {
        self.times = times;
        self
    }

    const fn args(mut self, args: &'static str) -> Self {
        self.args = args;
        self
    }

    const fn since_windows_11(mut self) -> Self {
        self.from_build = 22000;
        self
    }

    const fn on_demand(mut self) -> Self {
        self.runs = false;
        self
    }
}

const DEFENDER: &str = r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18.26110.6-0";
const APPS: &str = r"C:\Windows\SystemApps";

/// In the order in which they start.
#[rustfmt::skip]
pub(in super::super) const SYSTEM: &[SystemPart] = &[
    windows("System", "", "").class(ProcClass::System).size(1, 248, 5400).habit(habit(48, 60, 40, 0, 0)),
    windows("Secure System", "", "System").class(ProcClass::SecureSystem).size(38, 2, 0).habit(habit(0, 0, 0, 0, 0)).since_windows_11(),
    windows("Registry", "", "System").class(ProcClass::Registry).size(62, 4, 0).habit(habit(1, 12, 4, 0, 0)),
    windows("smss.exe", "Windows Session Manager", "System").size(1, 2, 60).priority(11).critical().protected(),
    windows("csrss.exe", "Client Server Runtime Process", "").size(2, 14, 890).priority(13).critical().protected(),
    windows("wininit.exe", "Windows Start-Up Application", "").size(1, 3, 180).priority(13).critical().protected(),
    windows("services.exe", "Services and Controller app", "wininit.exe").size(5, 9, 820).priority(9).critical().protected().habit(habit(4, 30, 0, 0, 0)),
    windows("lsass.exe", "Local Security Authority Process", "wininit.exe").size(12, 12, 1890).priority(9).critical().protected().habit(habit(4, 40, 1, 0, 0)),
    windows("fontdrvhost.exe", "Usermode Font Driver Host", "wininit.exe").size(2, 6, 50),
    windows("Memory Compression", "", "System").class(ProcClass::MemoryCompression).size(180, 58, 0).habit(habit(3, 60, 0, 0, 0)),
    windows("MsMpEng.exe", "Antimalware Service Executable", "services.exe").folder(DEFENDER).size(255, 32, 960).protected().habit(habit(26, 480, 60, 0, 0)),
    windows("MpDefenderCoreService.exe", "Antimalware Core Service", "services.exe").folder(DEFENDER).size(13, 14, 340).protected().since_windows_11(),
    windows("NisSrv.exe", "Microsoft Network Realtime Inspection Service", "services.exe").folder(DEFENDER).size(7, 8, 220).protected(),
    windows("SecurityHealthService.exe", "Windows Security Health Service", "services.exe").size(5, 9, 330).protected(),
    windows("spoolsv.exe", "Spooler SubSystem App", "services.exe").size(7, 14, 480),
    windows("SearchIndexer.exe", "Microsoft Windows Search Indexer", "services.exe").args("/Embedding").size(48, 22, 790).habit(habit(6, 260, 40, 0, 0)),
    windows("audiodg.exe", "Windows Audio Device Graph Isolation", "AudioSrv").args("0x568 0x5bc").size(15, 12, 310).habit(habit(12, 20, 0, 0, 0)),
    windows("WmiPrvSE.exe", "WMI Provider Host", "DcomLaunch").folder(r"C:\Windows\System32\wbem").size(13, 11, 330).habit(habit(3, 120, 0, 0, 0)),
    windows("dasHost.exe", "Device Association Framework Provider Host", "DeviceAssociationService").size(4, 6, 260),
    windows("TrustedInstaller.exe", "Windows Modules Installer", "services.exe").folder(r"C:\Windows\servicing").size(4, 7, 160).on_demand(),
    windows("TiWorker.exe", "Windows Modules Installer Worker", "DcomLaunch").folder(r"C:\Windows\WinSxS\amd64_microsoft-windows-servicingstack").args("-Embedding").size(118, 9, 410).on_demand(),

    session("csrss.exe", "Client Server Runtime Process", "").size(3, 15, 1020).priority(13).critical().protected().habit(habit(6, 30, 0, 0, 0)),
    session("winlogon.exe", "Windows Logon Application", "").size(3, 6, 290).priority(13).protected(),
    session("fontdrvhost.exe", "Usermode Font Driver Host", "winlogon.exe").size(7, 6, 60),
    session("dwm.exe", "Desktop Window Manager", "winlogon.exe").args("\"dwm.exe\"").size(98, 22, 1640).priority(13).habit(habit(58, 110, 0, 0, 34)),
    person("sihost.exe", "Shell Infrastructure Host", "UserManager").size(9, 12, 690),
    person("taskhostw.exe", "Host Process for Windows Tasks", "Schedule").args("{222A245B-E637-4AE9-A93F-A59CA119A75E}").size(8, 11, 380),
    person("ctfmon.exe", "CTF Loader", "TextInputManagementService").size(11, 10, 470),
    person("explorer.exe", "Windows Explorer", "").folder(r"C:\Windows").size(146, 82, 3350).habit(habit(20, 280, 10, 0, 2)),
    person("ShellExperienceHost.exe", "Windows Shell Experience Host", "DcomLaunch").package("Microsoft.Windows.ShellExperienceHost_cw5n1h2txyewy", r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy").size(28, 24, 620).sleeps(),
    person("StartMenuExperienceHost.exe", "Windows Start Experience Host", "DcomLaunch").package("Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy", r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy").size(34, 20, 760),
    person("SearchHost.exe", "SearchHost.exe", "DcomLaunch").package("MicrosoftWindows.Client.CBS_cw5n1h2txyewy", r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy").size(88, 46, 1480).since_windows_11().habit(habit(2, 160, 2, 1, 0)),
    person("TextInputHost.exe", "TextInputHost.exe", "DcomLaunch").package("MicrosoftWindows.Client.Core_cw5n1h2txyewy", APPS).size(19, 17, 540).since_windows_11(),
    person("RuntimeBroker.exe", "Runtime Broker", "DcomLaunch").args("-Embedding").times(3).size(7, 6, 310),
    person("ApplicationFrameHost.exe", "Application Frame Host", "DcomLaunch").args("-Embedding").size(12, 8, 370),
    person("SystemSettings.exe", "Settings", "DcomLaunch").package("windows.immersivecontrolpanel_cw5n1h2txyewy", r"C:\Windows\ImmersiveControlPanel").args("-ServerName:microsoft.windows.immersivecontrolpanel").size(31, 19, 740).sleeps(),
    person("SecurityHealthSystray.exe", "Windows Security notification icon", "explorer.exe").size(2, 4, 170),
    person("backgroundTaskHost.exe", "Background Task Host", "DcomLaunch").args("-ServerName:BackgroundTaskHost.WebAccountProvider").size(9, 9, 280).habit(habit(30, 90, 4, 0, 0)).on_demand(),
    person("smartscreen.exe", "Windows Defender SmartScreen", "DcomLaunch").args("-Embedding").size(8, 9, 400),
    person("dllhost.exe", "COM Surrogate", "DcomLaunch").args("/Processid:{AB8902B4-09CA-4BB6-B78D-A8F59079A8D5}").size(5, 7, 240),
];
