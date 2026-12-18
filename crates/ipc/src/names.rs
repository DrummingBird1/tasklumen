//! Names that more than one program uses.
//!
//! During an upgrade, programs of two versions run side by side, and shortcuts, tasks and other
//! programs keep these names for years. So a name can be added here, but none may change or get
//! another meaning.

/// Also the name of the folder in Program Files and of the entry in Settings > Apps.
pub const PRODUCT: &str = "Tasklumen";

/// Tells the taskbar which windows and which Start menu entry belong together.
pub const APP_USER_MODEL_ID: &str = "Tasklumen.Tasklumen";

/// Programs and files of an installation.
pub mod file {
    pub const APP: &str = "tasklumen.exe";
    /// The command line. The small program with the same name outside the folder of a version
    /// starts the one of the current version.
    pub const CLI: &str = "tl.exe";
    pub const LAUNCHER: &str = "tasklumen-launcher.exe";
    pub const ELEVATE: &str = "tasklumen-elevate.exe";
    pub const SERVICE: &str = "tasklumen-service.exe";
    pub const SETUP: &str = "tasklumen-setup.exe";
    /// The small program of [`CLI`], as it lies in the folder of each version. Setup copies it and
    /// the launcher from there to their places without a version.
    pub const SHIM: &str = "tasklumen-shim.exe";
    /// The programs in the folder of a version. There may be more files.
    pub const PROGRAMS: [&str; 7] = [APP, CLI, LAUNCHER, ELEVATE, SERVICE, SETUP, SHIM];
    /// Names, sizes and hashes of the files of a version, in the folder of that version.
    pub const LIST: &str = "files.lst";
    /// Open without sharing while a setup runs. The file itself stays and says nothing.
    pub const LOCK: &str = "setup.lock";
    /// Beside the app of a portable copy.
    pub const PORTABLE: &str = "tasklumen.portable";
    /// Windows' own Task Manager, in System32.
    pub const TASK_MANAGER: &str = "Taskmgr.exe";
}

/// Keys and values of the registry. A key is written without its root: those that begin with
/// `SOFTWARE` or `SYSTEM` are meant in the 64-bit view of `HKEY_LOCAL_MACHINE`, unless their
/// comment says otherwise.
pub mod registry {
    /// Administrators write it, everybody reads it.
    pub const MACHINE: &str = r"SOFTWARE\Tasklumen";
    /// `REG_SZ`, the folder in Program Files. Written last by the first installation.
    pub const INSTALL_DIR: &str = "InstallDir";
    /// `REG_SZ`, an [`crate::version::AppVersion`]. It decides which version runs.
    pub const CURRENT_VERSION: &str = "CurrentVersion";
    /// `REG_BINARY`, 12 bytes, little endian: epoch (4) and number (8) of the newest release that
    /// has proven itself here.
    pub const MAX_SEQ: &str = "MaxSeq";
    /// `REG_BINARY`, 8 bytes for each key that signs nothing any more.
    pub const REVOKED_KEYS: &str = "RevokedKeys";

    pub const SETUP: &str = r"SOFTWARE\Tasklumen\Setup";
    /// `REG_SZ`, what setup is doing. Empty or absent: nothing is unfinished.
    pub const JOURNAL: &str = "Journal";
    /// `REG_SZ`, how the last run of setup ended.
    pub const LAST_RESULT: &str = "LastResult";

    /// What setup remembers about the replacement of Windows Task Manager. A note for setup, not
    /// the truth: that is [`DEBUGGER`].
    pub const REPLACEMENT: &str = r"SOFTWARE\Tasklumen\Replacement";
    /// `REG_DWORD`: 0 off, 1 turning on, 2 on, 3 turning off.
    pub const STATE: &str = "State";
    /// `REG_SZ`, exactly what we wrote to [`DEBUGGER`].
    pub const OURS: &str = "Ours";
    /// `REG_DWORD`: 0 there was no value before ours, 1 there was one.
    pub const PREV_KIND: &str = "PrevKind";
    /// `REG_DWORD`, the type of the previous value.
    pub const PREV_TYPE: &str = "PrevType";
    /// `REG_BINARY`, the bytes of the previous value.
    pub const PREV_DATA: &str = "PrevData";
    /// `REG_DWORD`, 1 if we created the key [`TASK_MANAGER_OPTIONS`].
    pub const KEY_CREATED: &str = "KeyCreated";

    /// Lives until Windows restarts. The service creates it when its pipe is ready.
    pub const SERVICE: &str = r"SOFTWARE\Tasklumen\Service";
    /// `REG_SZ`, a name that [`super::pipe::is_service`] accepts.
    pub const PIPE_NAME: &str = "PipeName";

    /// "Image File Execution Options" of Windows Task Manager.
    pub const TASK_MANAGER_OPTIONS: &str = concat!(
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        r"\Image File Execution Options\taskmgr.exe"
    );
    /// The program that Windows starts instead.
    pub const DEBUGGER: &str = "Debugger";
    /// `REG_DWORD`. If set, another tool uses options that depend on the path.
    pub const USE_FILTER: &str = "UseFilter";

    /// Rules of AppLocker for programs: one subkey for each.
    pub const APPLOCKER_EXE: &str = r"SOFTWARE\Policies\Microsoft\Windows\SrpV2\Exe";

    /// Below the hive of a user.
    pub const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
    /// `REG_DWORD`, not 0: this user may not open a task manager.
    pub const DISABLE_TASK_MANAGER: &str = "DisableTaskMgr";

    /// Below the hive of a user. The value has the name [`super::PRODUCT`].
    pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    /// The entry in Settings > Apps. Below `HKEY_CURRENT_USER` for a per-user copy.
    pub const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tasklumen";

    /// The source of [`super::event`] in the application log.
    pub const EVENT_SOURCE: &str =
        r"SYSTEM\CurrentControlSet\Services\EventLog\Application\Tasklumen";
    /// `REG_EXPAND_SZ`, the file with the texts of the events.
    pub const EVENT_MESSAGE_FILE: &str = "EventMessageFile";
    /// `REG_DWORD`, 7: errors, warnings and information.
    pub const TYPES_SUPPORTED: &str = "TypesSupported";
}

pub mod service {
    pub const NAME: &str = "TasklumenSvc";
    /// All that it needs. Windows takes the others away from it when it starts.
    pub const PRIVILEGES: [&str; 3] = [
        "SeDebugPrivilege",
        "SeImpersonatePrivilege",
        "SeSystemProfilePrivilege",
    ];
    /// The ETW session that counts the bytes of each process.
    pub const ETW_SESSION: &str = "Tasklumen-Net";
}

/// Tasks of the Task Scheduler.
pub mod task {
    pub const FOLDER: &str = r"\Tasklumen";
    /// Removes our value from [`super::registry::DEBUGGER`] when the launcher cannot run. It runs
    /// as SYSTEM and consists of programs of Windows only. Every user may start it.
    pub const GUARD: &str = "TaskManagerGuard";
    /// Runs the launcher with [`super::arg::SELF_CHECK`] as each user who signs in.
    pub const CHECK: &str = "LauncherCheck";
}

/// Objects in the session of the user.
pub mod object {
    use crate::ids::Nonce;

    /// The shared memory with an [`crate::instance::InstanceInfo`]. Whoever creates it is the one
    /// Tasklumen of this session.
    pub const INSTANCE: &str = r"Local\Tasklumen.Instance";
    /// While this event exists, the launcher opens Windows Task Manager.
    pub const INBOX_BYPASS: &str = r"Local\Tasklumen.InboxBypass";

    /// The event that a window sets once it is there.
    pub fn ready(nonce: Nonce) -> String {
        format!(r"Local\Tasklumen.Ready.{nonce}")
    }

    /// The event that the launcher sets in the live test of the replacement.
    pub fn self_test(nonce: Nonce) -> String {
        format!(r"Local\Tasklumen.SelfTest.{nonce}")
    }
}

pub mod pipe {
    use crate::ids::Nonce;

    const SERVICE: &str = r"\\.\pipe\Tasklumen.v1.";
    const INSTANCE: &str = r"\\.\pipe\Tasklumen.App.v1.";

    pub fn service(nonce: Nonce) -> String {
        format!("{SERVICE}{nonce}")
    }

    /// Whether a name from the registry can be the pipe of the service. It excludes every other
    /// path, so a wrong entry cannot lead to a file or to another PC.
    pub fn is_service(name: &str) -> bool {
        name.strip_prefix(SERVICE)
            .is_some_and(|nonce| nonce.parse::<Nonce>().is_ok())
    }

    pub fn instance(nonce: Nonce) -> String {
        format!("{INSTANCE}{nonce}")
    }
}

/// Hidden windows of the app.
pub mod window_class {
    /// Gets the messages of Windows, and those of a setup that wants to close the app.
    pub const NOTIFY: &str = "Tasklumen.Notify";
    pub const TRAY: &str = "Tasklumen.Tray";
}

/// What the programs return.
pub mod exit {
    pub const OK: u32 = 0;

    /// The app: its window could not be opened, or was not there after 30 seconds.
    pub const NO_WINDOW: u32 = 10;
    /// The app: its window no longer draws.
    pub const NOT_DRAWING: u32 = 11;
    /// The app and the launcher: the running Tasklumen does not answer or belongs to another
    /// account, so Windows Task Manager has been opened.
    pub const OPENED_WINDOWS_TASK_MANAGER: u32 = 12;

    /// Setup: it failed, and everything is as it was before.
    pub const FAILED_AND_UNDONE: u32 = 1;
    /// Setup: another copy of Tasklumen is in use.
    pub const IN_USE: u32 = 2;
    /// Setup: this needs administrator rights.
    pub const NEEDS_ADMINISTRATOR: u32 = 3;

    /// `tl.exe` outside the folder of a version: there is no current version.
    pub const NO_VERSION: u32 = 2;
}

/// Words on the command lines. A program ignores a word that it does not know, so a newer program
/// can start an older one.
pub mod arg {
    /// Every one of [`super::file::PROGRAMS`]: load, check yourself, end with 0. Nothing becomes
    /// visible, and no other program is asked. Setup does this with a new version before it uses
    /// it.
    pub const SELF_CHECK: &str = "--selfcheck";

    /// App and launcher: only the icon in the tray.
    pub const TRAY: &str = "--tray";
    /// App: a [`crate::ids::Nonce`] follows. Set the event [`super::object::ready`] when the
    /// window is there.
    pub const READY: &str = "--ready";
    /// App: measure the start.
    pub const STARTUP_BENCH: &str = "--startup-bench";
    /// App: a nonce follows. Start Windows Task Manager once and see who answers.
    pub const REPLACEMENT_TEST: &str = "--replacement-test";
    /// App: remove what belongs to this user.
    pub const UNINSTALL: &str = "--uninstall";

    /// Launcher: started by Windows instead of its Task Manager. The original command line
    /// follows, and nothing of it is used.
    pub const IFEO: &str = "--ifeo";
    /// Launcher: from the Start menu or the taskbar.
    pub const OPEN: &str = "--open";
    /// Launcher: open Windows Task Manager.
    pub const INBOX: &str = "--inbox";
    /// On the command line of Windows Task Manager, directly followed by a nonce. The only word
    /// that the launcher reads after [`IFEO`].
    pub const SELF_TEST: &str = "--tasklumen-selftest=";

    /// Elevate: a [`crate::ids::GrantRequestId`] follows.
    pub const APPROVE: &str = "--approve";

    /// Setup: the replacement of Windows Task Manager. [`ON`] or [`OFF`] follows.
    pub const REPLACE: &str = "replace";
    pub const ON: &str = "--on";
    pub const OFF: &str = "--off";
    /// Setup: the SHA-256 of the value of another tool follows, which the user agreed to replace.
    pub const INSTEAD_OF: &str = "--instead-of";
    /// Setup: install the package that [`PACKAGE`] names.
    pub const APPLY: &str = "apply";
    /// Setup: a path follows.
    pub const PACKAGE: &str = "--package";
    pub const ALLOW_DOWNGRADE: &str = "--allow-downgrade";
    /// Setup of a version: tell Windows about the service, the tasks and the event source of this
    /// version. The running setup holds the lock and decides what happens next.
    pub const REGISTER: &str = "register";
    /// Setup: finish or undo what the journal names.
    pub const REPAIR: &str = "repair";
    /// Setup: remove everything.
    pub const REMOVE: &str = "uninstall";
    /// Setup: no window and no question.
    pub const SILENT: &str = "--silent";
    pub const MACHINE: &str = "--machine";
    pub const USER: &str = "--user";
}

/// Events in the application log, source [`PRODUCT`].
///
/// Their numbers lie between 1 and 1000, because the file with their texts is a program of
/// Windows, `EventCreate.exe`, which has the text "%1" for each of them. So we need no library with
/// texts of our own. What an event says is written in English by [`crate::win::event_log`].
pub mod event {
    /// `REG_EXPAND_SZ` for [`super::registry::EVENT_MESSAGE_FILE`].
    pub const MESSAGE_FILE: &str = r"%SystemRoot%\System32\EventCreate.exe";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u16)]
    pub enum Event {
        /// An administrator has approved a connection.
        Grant = 100,
        GrantEnded = 101,
        GrantRefused = 102,
        /// An action was carried out, with its result.
        Action = 110,
        ActionRefused = 111,
        /// A client broke the rules of the pipe and was disconnected.
        Protocol = 120,
        /// Something in Windows does not work as it should, and the service goes on without it.
        Degraded = 130,
        /// The service could not start, or had to stop.
        Failed = 131,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Level {
        Information,
        Warning,
        Error,
    }

    impl Event {
        pub const fn level(self) -> Level {
            match self {
                Self::Grant | Self::GrantEnded | Self::Action => Level::Information,
                Self::GrantRefused | Self::ActionRefused | Self::Protocol | Self::Degraded => {
                    Level::Warning
                }
                Self::Failed => Level::Error,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Nonce;

    #[test]
    fn only_the_pipe_of_the_service_is_accepted() {
        let nonce = Nonce([0xa5; 16]);
        let name = pipe::service(nonce);
        assert_eq!(name, format!(r"\\.\pipe\Tasklumen.v1.{}", "a5".repeat(16)));
        assert!(pipe::is_service(&name));
        for wrong in [
            String::new(),
            pipe::instance(nonce),
            name.to_uppercase(),
            name.replace('.', "?"),
            name.replace(r"\\.\", r"\\server\"),
            format!("{name}0"),
            format!(r"{name}\x"),
            format!("{name}\0"),
            name[..name.len() - 1].to_owned(),
            name.replace("a5a5", r"a5\.."),
        ] {
            assert!(!pipe::is_service(&wrong), "{wrong}");
        }
    }
}
