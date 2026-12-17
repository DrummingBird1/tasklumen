//! Why the launcher was started.

use std::ffi::OsStr;
use tasklumen_ipc::ids::Nonce;
use tasklumen_ipc::names::arg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// By Windows, in place of its Task Manager.
    Ifeo,
    /// From the Start menu or the taskbar, or by hand.
    Open,
    /// When the user has signed in: only the icon in the tray.
    Tray,
    /// Open Windows Task Manager.
    Inbox,
    /// Show that this file can run here.
    SelfCheck,
    /// By Windows, in a test of the replacement.
    SelfTest(Nonce),
}

impl Entry {
    /// From the command line without the name of the program.
    ///
    /// Words are only compared with ours. The first one that we know decides, and all others are
    /// ignored, because a newer program may add some. After [`arg::IFEO`] comes the command line
    /// that was meant for Windows Task Manager, and there only the word of the test counts.
    pub fn of<T: AsRef<OsStr>>(arguments: impl IntoIterator<Item = T>) -> Self {
        let mut words = arguments.into_iter();
        let entry = words.find_map(|word| {
            Some(match word.as_ref().to_str()? {
                arg::IFEO => Self::Ifeo,
                arg::OPEN => Self::Open,
                arg::TRAY => Self::Tray,
                arg::INBOX => Self::Inbox,
                arg::SELF_CHECK => Self::SelfCheck,
                _ => return None,
            })
        });
        match entry {
            Some(Self::Ifeo) => words
                .find_map(|word| self_test(word.as_ref()))
                .map_or(Self::Ifeo, Self::SelfTest),
            Some(entry) => entry,
            None => Self::Open,
        }
    }
}

fn self_test(word: &OsStr) -> Option<Nonce> {
    word.to_str()?.strip_prefix(arg::SELF_TEST)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TASK_MANAGER: &str = r"C:\Windows\System32\Taskmgr.exe";

    fn of(words: &[&str]) -> Entry {
        Entry::of(words)
    }

    #[test]
    fn the_first_word_that_we_know_decides() {
        for (words, entry) in [
            (&[][..], Entry::Open),
            (&["--open"], Entry::Open),
            (&["--tray"], Entry::Tray),
            (&["--inbox"], Entry::Inbox),
            (&["--selfcheck"], Entry::SelfCheck),
            (&["--ifeo", TASK_MANAGER], Entry::Ifeo),
            // A word of a later version.
            (&["--new", "--tray"], Entry::Tray),
            (&["--new"], Entry::Open),
            // Not our spelling.
            (&["--TRAY", "/tray", "tray", "--tray=1"], Entry::Open),
        ] {
            assert_eq!(of(words), entry, "{words:?}");
        }
    }

    #[test]
    fn what_was_meant_for_task_manager_changes_nothing() {
        for word in [
            "--inbox",
            "--tray",
            "--selfcheck",
            "--open",
            "/4",
            "\u{fffd}",
        ] {
            let words = ["--ifeo", TASK_MANAGER, word];
            assert_eq!(of(&words), Entry::Ifeo, "{word}");
        }
    }

    #[test]
    fn a_test_is_recognised_only_after_windows_started_us() {
        let word = format!("--tasklumen-selftest={}", "0f".repeat(16));
        let test = Entry::SelfTest(Nonce([0x0f; 16]));
        assert_eq!(of(&["--ifeo", TASK_MANAGER, &word]), test);
        assert_eq!(of(&["--ifeo", TASK_MANAGER, "/4", &word]), test);
        assert_eq!(of(&[&word]), Entry::Open);
        assert_eq!(of(&["--open", &word]), Entry::Open);
        for wrong in [word[..word.len() - 1].to_owned(), format!("{word}0")] {
            assert_eq!(of(&["--ifeo", TASK_MANAGER, &wrong]), Entry::Ifeo);
        }
    }
}
