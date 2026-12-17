//! The services of Windows that the simulated PCs have. A real PC has about three times as many;
//! these are the ones that a person looks for, or that a rule knows.

use crate::model::ServiceStart::{self, Automatic, AutomaticDelayed, Disabled, Manual};

#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Service {
    pub(in super::super) name: &'static str,
    pub(in super::super) display_name: &'static str,
    pub(in super::super) about: &'static str,
    pub(in super::super) host: Host,
    pub(in super::super) start: ServiceStart,
    /// It runs from the beginning.
    pub(in super::super) runs: bool,
    /// Memory of its process.
    pub(in super::super) mib: u16,
}

/// In which process a service runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Host {
    /// A program of its own.
    Program(&'static str),
    /// The host for services, with this group. Every service has a process of its own, except on a
    /// PC with little memory.
    Alone(&'static str),
    /// The same, but always together with the others of the group.
    Together(&'static str),
    /// Once for every person who is signed in.
    Person(&'static str),
}

use Host::{Alone, Person, Program, Together};

const fn runs(
    name: &'static str,
    display_name: &'static str,
    about: &'static str,
    host: Host,
    start: ServiceStart,
    mib: u16,
) -> Service {
    Service {
        name,
        display_name,
        about,
        host,
        start,
        runs: true,
        mib,
    }
}

const fn waits(
    name: &'static str,
    display_name: &'static str,
    about: &'static str,
    host: Host,
    start: ServiceStart,
) -> Service {
    let mut service = runs(name, display_name, about, host, start, 6);
    service.runs = false;
    service
}

const NET: Host = Alone("netsvcs -p");
const LOCAL: Host = Alone("LocalService -p");
const LOCAL_RESTRICTED: Host = Alone("LocalServiceNetworkRestricted -p");
const SYSTEM_RESTRICTED: Host = Alone("LocalSystemNetworkRestricted -p");
const NETWORK: Host = Alone("NetworkService -p");
const NO_NETWORK: Host = Alone("LocalServiceNoNetwork -p");
const LAUNCH: Host = Together("DcomLaunch -p");
const CALLS: Host = Together("RPCSS -p");
const FIREWALL: Host = Together("LocalServiceNoNetworkFirewall -p");
const UNISTACK: Host = Person("UnistackSvcGroup");

#[rustfmt::skip]
pub(in super::super) const SERVICES: &[Service] = &[
    runs("BrokerInfrastructure", "Background Tasks Infrastructure Service", "Decides which background tasks may run.", LAUNCH, Automatic, 14),
    runs("DcomLaunch", "DCOM Server Process Launcher", "Starts parts of programs that other programs ask for.", LAUNCH, Automatic, 0),
    runs("PlugPlay", "Plug and Play", "Notices new hardware.", LAUNCH, Manual, 0),
    runs("Power", "Power", "Applies the power plan.", LAUNCH, Automatic, 0),
    runs("SystemEventsBroker", "System Events Broker", "Starts background tasks when something happens.", LAUNCH, Automatic, 0),
    runs("LSM", "Local Session Manager", "Manages the people who are signed in.", Alone("DcomLaunch -p"), Automatic, 4),
    runs("RpcEptMapper", "RPC Endpoint Mapper", "Tells programs how to reach each other.", CALLS, Automatic, 9),
    runs("RpcSs", "Remote Procedure Call (RPC)", "Lets programs call each other.", CALLS, Automatic, 0),
    runs("BFE", "Base Filtering Engine", "Applies the rules of the firewall.", FIREWALL, Automatic, 16),
    runs("mpssvc", "Windows Defender Firewall", "Keeps unwanted connections out.", FIREWALL, Automatic, 0),
    runs("EventLog", "Windows Event Log", "Keeps the event logs.", LOCAL_RESTRICTED, Automatic, 15),
    runs("Dhcp", "DHCP Client", "Gets the address of this PC in the network.", LOCAL_RESTRICTED, Automatic, 4),
    runs("AudioSrv", "Windows Audio", "Manages sound for programs.", LOCAL_RESTRICTED, Automatic, 9),
    runs("AudioEndpointBuilder", "Windows Audio Endpoint Builder", "Manages loudspeakers and microphones.", SYSTEM_RESTRICTED, Automatic, 5),
    runs("TimeBrokerSvc", "Time Broker", "Starts background tasks at a set time.", LOCAL_RESTRICTED, Manual, 4),
    runs("wscsvc", "Security Center", "Watches the state of the protection.", LOCAL_RESTRICTED, AutomaticDelayed, 5),
    runs("lmhosts", "TCP/IP NetBIOS Helper", "Finds PCs by name in old networks.", LOCAL_RESTRICTED, Manual, 2),
    runs("SysMain", "SysMain", "Loads often used programs into memory early.", SYSTEM_RESTRICTED, Automatic, 48),
    runs("TrkWks", "Distributed Link Tracking Client", "Keeps shortcuts right when files move.", SYSTEM_RESTRICTED, Automatic, 3),
    runs("NcbService", "Network Connection Broker", "Lets apps from the store get messages.", SYSTEM_RESTRICTED, Manual, 5),
    runs("StorSvc", "Storage Service", "Manages storage settings and drives.", SYSTEM_RESTRICTED, AutomaticDelayed, 6),
    runs("PcaSvc", "Program Compatibility Assistant Service", "Watches old programs for problems.", SYSTEM_RESTRICTED, Automatic, 4),
    runs("DeviceAssociationService", "Device Association Service", "Pairs devices with this PC.", SYSTEM_RESTRICTED, Manual, 4),
    runs("DisplayEnhancementService", "Display Enhancement Service", "Manages brightness and night light.", SYSTEM_RESTRICTED, Manual, 5),
    runs("TextInputManagementService", "Text Input Management Service", "Connects keyboard, pen and touch with programs.", SYSTEM_RESTRICTED, Automatic, 6),
    runs("WlanSvc", "WLAN AutoConfig", "Finds wireless networks and connects to them.", SYSTEM_RESTRICTED, Automatic, 12),
    runs("wuauserv", "Windows Update", "Finds, downloads and installs updates.", NET, Manual, 18),
    runs("UsoSvc", "Update Orchestrator Service", "Decides when updates are installed.", NET, AutomaticDelayed, 12),
    runs("Schedule", "Task Scheduler", "Starts tasks at a set time.", NET, Automatic, 10),
    runs("ProfSvc", "User Profile Service", "Loads the profile of a person who signs in.", NET, Automatic, 3),
    runs("Themes", "Themes", "Manages the look of Windows.", NET, Automatic, 3),
    runs("UserManager", "User Manager", "Manages who is signed in to which app.", NET, Automatic, 6),
    runs("Winmgmt", "Windows Management Instrumentation", "Tells programs about this PC.", NET, Automatic, 14),
    runs("ShellHWDetection", "Shell Hardware Detection", "Offers actions when a disc or stick is inserted.", NET, Automatic, 3),
    runs("SENS", "System Event Notification Service", "Tells programs about system events.", NET, Automatic, 2),
    runs("iphlpsvc", "IP Helper", "Connects networks of different kinds.", NET, Automatic, 4),
    runs("TokenBroker", "Web Account Manager", "Signs apps in to web accounts.", NET, Manual, 8),
    runs("Appinfo", "Application Information", "Starts programs with administrator rights.", NET, Manual, 4),
    runs("gpsvc", "Group Policy Client", "Applies the policies of an administrator.", NET, Automatic, 5),
    runs("WpnService", "Windows Push Notifications System Service", "Receives notifications for apps.", NET, Automatic, 8),
    runs("InstallService", "Microsoft Store Install Service", "Installs apps from the store.", NET, Manual, 9),
    runs("LanmanServer", "Server", "Shares files and printers with the network.", Alone("smbsvcs"), AutomaticDelayed, 4),
    runs("LanmanWorkstation", "Workstation", "Opens shared folders of other PCs.", NETWORK, Automatic, 5),
    runs("Dnscache", "DNS Client", "Remembers the addresses of web sites.", NETWORK, Automatic, 8),
    runs("CryptSvc", "Cryptographic Services", "Checks signatures and certificates.", NETWORK, Automatic, 8),
    runs("NlaSvc", "Network Location Awareness", "Notices which network this PC is in.", NETWORK, Manual, 5),
    runs("DoSvc", "Delivery Optimization", "Shares downloads of updates with other PCs.", NETWORK, AutomaticDelayed, 14),
    runs("TermService", "Remote Desktop Services", "Lets people work on this PC from afar.", NETWORK, Manual, 7),
    runs("nsi", "Network Store Interface Service", "Reports changes of the network.", LOCAL, Automatic, 2),
    runs("EventSystem", "COM+ Event System", "Passes events to programs.", LOCAL, Automatic, 3),
    runs("FontCache", "Windows Font Cache Service", "Keeps often used fonts ready.", LOCAL, Automatic, 4),
    runs("netprofm", "Network List Service", "Names the networks of this PC.", LOCAL, Manual, 4),
    runs("CDPSvc", "Connected Devices Platform Service", "Connects this PC with other devices.", LOCAL, AutomaticDelayed, 7),
    runs("W32Time", "Windows Time", "Keeps the clock right.", LOCAL, Manual, 3),
    runs("DPS", "Diagnostic Policy Service", "Finds problems in parts of Windows.", NO_NETWORK, Automatic, 22),
    runs("CoreMessagingRegistrar", "CoreMessaging", "Connects the parts of the desktop.", NO_NETWORK, Automatic, 4),
    runs("CDPUserSvc", "Connected Devices Platform User Service", "Connects this PC with the devices of a person.", UNISTACK, Automatic, 8),
    runs("WpnUserService", "Windows Push Notifications User Service", "Shows notifications.", UNISTACK, Automatic, 9),
    runs("cbdhsvc", "Clipboard User Service", "Keeps the history of the clipboard.", Person("ClipboardSvcGroup -p"), Manual, 6),
    runs("Spooler", "Print Spooler", "Sends documents to printers.", Program("spoolsv.exe"), Automatic, 0),
    runs("WSearch", "Windows Search", "Keeps an index of files, so that a search is fast.", Program("SearchIndexer.exe"), AutomaticDelayed, 0),
    runs("WinDefend", "Microsoft Defender Antivirus Service", "Protects against malware.", Program("MsMpEng.exe"), Automatic, 0),
    runs("WdNisSvc", "Microsoft Defender Antivirus Network Inspection Service", "Protects against attacks from the network.", Program("NisSrv.exe"), Manual, 0),
    runs("MDCoreSvc", "Microsoft Defender Core Service", "Keeps the protection running.", Program("MpDefenderCoreService.exe"), Automatic, 0),
    runs("SecurityHealthService", "Windows Security Service", "Shows the state of the protection.", Program("SecurityHealthService.exe"), Manual, 0),
    runs("SamSs", "Security Accounts Manager", "Keeps the accounts of this PC.", Program("lsass.exe"), Automatic, 0),
    runs("VaultSvc", "Credential Manager", "Keeps passwords for programs.", Program("lsass.exe"), Manual, 0),
    waits("TrustedInstaller", "Windows Modules Installer", "Installs parts of Windows.", Program("TrustedInstaller.exe"), Manual),
    waits("BITS", "Background Intelligent Transfer Service", "Downloads while the network has nothing else to do.", NET, AutomaticDelayed),
    waits("WaaSMedicSvc", "WaaSMedicSvc", "Repairs Windows Update.", Alone("wusvcs -p"), Manual),
    waits("AppXSvc", "AppX Deployment Service (AppXSVC)", "Installs and removes apps from the store.", Alone("wsappx -p"), Manual),
    waits("BDESVC", "BitLocker Drive Encryption Service", "Unlocks encrypted drives.", NET, Manual),
    waits("bthserv", "Bluetooth Support Service", "Finds and pairs Bluetooth devices.", LOCAL, Manual),
    waits("defragsvc", "Optimize drives", "Puts files on hard disks in order.", Alone("defragsvc"), Manual),
    waits("Fax", "Fax", "Sends and receives faxes.", Program("spoolsv.exe"), Manual),
    waits("lfsvc", "Geolocation Service", "Finds out where this PC is.", NET, Manual),
    waits("MSiSCSI", "Microsoft iSCSI Initiator Service", "Connects drives over the network.", NET, Manual),
    waits("RemoteRegistry", "Remote Registry", "Lets people change the registry from afar.", Alone("localService"), Disabled),
    waits("SCardSvr", "Smart Card", "Reads smart cards.", Alone("LocalServiceAndNoImpersonation"), Manual),
    waits("seclogon", "Secondary Logon", "Starts programs as another person.", NET, Manual),
    waits("SensorService", "Sensor Service", "Reads sensors, for example for brightness.", SYSTEM_RESTRICTED, Manual),
    waits("smphost", "Microsoft Storage Spaces SMP", "Manages storage spaces.", Alone("smphost"), Manual),
    waits("SSDPSRV", "SSDP Discovery", "Finds devices in the network.", Alone("LocalServiceAndNoImpersonation -p"), Manual),
    waits("swprv", "Microsoft Software Shadow Copy Provider", "Makes copies of drives for backups.", Alone("swprv"), Manual),
    waits("WbioSrvc", "Windows Biometric Service", "Recognizes faces and fingers.", Alone("WbioSvcGroup"), Manual),
    waits("WebClient", "WebClient", "Opens folders on web servers.", LOCAL, Manual),
    waits("WerSvc", "Windows Error Reporting Service", "Reports crashes of programs.", Alone("WerSvcGroup"), Manual),
    waits("WinRM", "Windows Remote Management (WS-Management)", "Lets administrators manage this PC from afar.", NETWORK, Manual),
    waits("wisvc", "Windows Insider Service", "Offers previews of Windows.", NET, Manual),
];
