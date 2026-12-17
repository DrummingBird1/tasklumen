//! What the launcher does. Nothing here asks Windows: the facts are given, and for every
//! combination of them there is an answer.

use crate::entry::Entry;
use tasklumen_ipc::ids::Nonce;

/// What the launcher knows before it opens anything. If something could not be found out, it is set
/// to the value that leads to Windows Task Manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ctx {
    pub entry: Entry,
    /// Somebody is opening Windows Task Manager at this moment.
    pub bypass_marker: bool,
    pub safe_mode: bool,
    /// The administrator does not allow the user who is signed in to open a task manager.
    pub policy_disabled: bool,
    /// The account of this process.
    pub user: UserKind,
    /// Not the sign-in screen, and not a desktop that another program has made.
    pub default_desktop: bool,
    /// The app of the current version is there.
    pub app: bool,
    /// This process has administrator rights.
    pub elevated: bool,
    pub shell: Shell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserKind {
    /// Somebody who can sign in.
    Normal,
    System,
    Service,
}

/// Where the rights of the user can come from. The same three as in
/// [`tasklumen_ipc::win::shell::Shell`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Medium,
    AlsoElevated,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// Open Windows Task Manager.
    Inbox(Why),
    /// Show the running Tasklumen, or start it.
    App(Drop),
    /// Open nothing at all.
    Nothing(Why),
    SelfCheck,
    /// Decide again as if Windows had started us, and say only whether that is [`Launch::App`].
    SelfTest(Nonce),
}

/// How the app gets its rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    /// It gets ours. They are those of the user, or there are no lower ones.
    None,
    /// It gets those of [`Shell::Medium`] as if that had started it.
    ParentProcess,
}

/// Why Tasklumen is not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The user wants Windows Task Manager.
    Asked,
    Marker,
    SafeMode,
    /// Windows Task Manager shows the message of Windows about it.
    Policy,
    NotUserDesktop,
    AppMissing,
    NoShell,
}

pub fn decide(c: &Ctx) -> Launch {
    match c.entry {
        Entry::SelfCheck => return Launch::SelfCheck,
        Entry::SelfTest(nonce) => return Launch::SelfTest(nonce),
        Entry::Inbox => return Launch::Inbox(Why::Asked),
        Entry::Ifeo if c.bypass_marker => return Launch::Inbox(Why::Marker),
        Entry::Ifeo if c.safe_mode => return Launch::Inbox(Why::SafeMode),
        Entry::Ifeo if c.policy_disabled => return Launch::Inbox(Why::Policy),
        Entry::Ifeo | Entry::Open | Entry::Tray => {}
    }
    // Signing in must never open Windows Task Manager by itself.
    let fail = if c.entry == Entry::Tray {
        Launch::Nothing
    } else {
        Launch::Inbox
    };
    if c.user != UserKind::Normal || !c.default_desktop {
        return fail(Why::NotUserDesktop);
    }
    if !c.app {
        return fail(Why::AppMissing);
    }
    match (c.elevated, c.shell) {
        (false, _) | (true, Shell::AlsoElevated) => Launch::App(Drop::None),
        (true, Shell::Medium) => Launch::App(Drop::ParentProcess),
        (true, Shell::Missing) => fail(Why::NoShell),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somebody has pressed Ctrl+Shift+Esc, and everything is as it should be.
    const NORMAL: Ctx = Ctx {
        entry: Entry::Ifeo,
        bypass_marker: false,
        safe_mode: false,
        policy_disabled: false,
        user: UserKind::Normal,
        default_desktop: true,
        app: true,
        elevated: false,
        shell: Shell::Medium,
    };
    const ELEVATED: Ctx = Ctx {
        elevated: true,
        ..NORMAL
    };
    const NONCE: Nonce = Nonce([7; 16]);

    #[test]
    fn every_situation_has_its_answer() {
        use Launch::{App, Inbox, Nothing};

        // The situation; what Ctrl+Shift+Esc opens; what the Start menu opens; what the sign-in
        // opens.
        let rows = [
            ("a normal day", NORMAL, App(Drop::None)),
            (
                "Explorer has ended",
                Ctx {
                    shell: Shell::Missing,
                    ..NORMAL
                },
                App(Drop::None),
            ),
            ("with rights", ELEVATED, App(Drop::ParentProcess)),
            (
                "with rights, and nobody has less",
                Ctx {
                    shell: Shell::AlsoElevated,
                    ..ELEVATED
                },
                App(Drop::None),
            ),
            (
                "with rights, and no shell",
                Ctx {
                    shell: Shell::Missing,
                    ..ELEVATED
                },
                Inbox(Why::NoShell),
            ),
            (
                "the sign-in screen",
                Ctx {
                    default_desktop: false,
                    ..NORMAL
                },
                Inbox(Why::NotUserDesktop),
            ),
            (
                "SYSTEM",
                Ctx {
                    user: UserKind::System,
                    ..ELEVATED
                },
                Inbox(Why::NotUserDesktop),
            ),
            (
                "a service",
                Ctx {
                    user: UserKind::Service,
                    ..NORMAL
                },
                Inbox(Why::NotUserDesktop),
            ),
            (
                "no app",
                Ctx {
                    app: false,
                    ..NORMAL
                },
                Inbox(Why::AppMissing),
            ),
        ];
        for (name, ctx, answer) in rows {
            let with = |entry| decide(&Ctx { entry, ..ctx });
            assert_eq!(with(Entry::Ifeo), answer, "{name}");
            assert_eq!(with(Entry::Open), answer, "{name}");
            let quiet = match answer {
                Inbox(why) => Nothing(why),
                answer => answer,
            };
            assert_eq!(with(Entry::Tray), quiet, "{name}");
        }

        // These three count only if Windows has started us. Somebody who opens Tasklumen by its
        // own name wants Tasklumen.
        for (name, ctx, why) in [
            (
                "Windows Task Manager is being opened",
                Ctx {
                    bypass_marker: true,
                    ..NORMAL
                },
                Why::Marker,
            ),
            (
                "Safe Mode",
                Ctx {
                    safe_mode: true,
                    ..NORMAL
                },
                Why::SafeMode,
            ),
            (
                "forbidden",
                Ctx {
                    policy_disabled: true,
                    ..NORMAL
                },
                Why::Policy,
            ),
        ] {
            let with = |entry| decide(&Ctx { entry, ..ctx });
            assert_eq!(with(Entry::Ifeo), Inbox(why), "{name}");
            assert_eq!(with(Entry::Open), App(Drop::None), "{name}");
            assert_eq!(with(Entry::Tray), App(Drop::None), "{name}");
        }
    }

    /// Every combination of facts with this entry.
    fn all(entry: Entry) -> impl Iterator<Item = Ctx> {
        (0_u32..1 << 6).flat_map(move |bits| {
            let bit = move |number: u32| bits & 1 << number != 0;
            let users = [UserKind::Normal, UserKind::System, UserKind::Service];
            let shells = [Shell::Medium, Shell::AlsoElevated, Shell::Missing];
            users.into_iter().flat_map(move |user| {
                shells.into_iter().map(move |shell| Ctx {
                    entry,
                    bypass_marker: bit(0),
                    safe_mode: bit(1),
                    policy_disabled: bit(2),
                    user,
                    default_desktop: bit(3),
                    app: bit(4),
                    elevated: bit(5),
                    shell,
                })
            })
        })
    }

    #[test]
    fn some_words_need_no_facts() {
        for (entry, answer) in [
            (Entry::SelfCheck, Launch::SelfCheck),
            (Entry::SelfTest(NONCE), Launch::SelfTest(NONCE)),
            (Entry::Inbox, Launch::Inbox(Why::Asked)),
        ] {
            assert_eq!(all(entry).count(), 576);
            assert!(all(entry).all(|ctx| decide(&ctx) == answer));
        }
    }

    #[test]
    fn whoever_asks_gets_a_task_manager() {
        for entry in [Entry::Ifeo, Entry::Open] {
            for ctx in all(entry) {
                let answer = decide(&ctx);
                assert!(
                    matches!(answer, Launch::Inbox(_) | Launch::App(_)),
                    "{ctx:?}"
                );
            }
        }
        // Nobody has asked, so nothing opens that nobody knows.
        for ctx in all(Entry::Tray) {
            let answer = decide(&ctx);
            assert!(
                matches!(answer, Launch::Nothing(_) | Launch::App(_)),
                "{ctx:?}"
            );
        }
    }

    #[test]
    fn the_app_never_gets_more_rights_than_the_user() {
        for entry in [Entry::Ifeo, Entry::Open, Entry::Tray] {
            for ctx in all(entry) {
                if decide(&ctx) == Launch::App(Drop::None) {
                    assert!(!ctx.elevated || ctx.shell == Shell::AlsoElevated, "{ctx:?}");
                }
                if let Launch::App(_) = decide(&ctx) {
                    assert!(ctx.app && ctx.default_desktop, "{ctx:?}");
                    assert_eq!(ctx.user, UserKind::Normal);
                }
            }
        }
    }
}
