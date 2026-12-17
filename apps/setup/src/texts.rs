//! Everything that setup says to the user, in one place.
//!
//! For another language write a file like those below and add it to [`ALL`]. Words in braces, such as
//! `{version}`, are filled in later and must stay as they are.

mod english;
mod hebrew;

static ALL: [Texts; 2] = [english::TEXTS, hebrew::TEXTS];

macro_rules! texts {
    ($($(#[$about:meta])* $name:ident,)*) => {
        #[derive(Debug)]
        pub struct Texts {
            /// The number that Windows has for the language, without the country.
            language: u16,
            pub from_right: bool,
            $($(#[$about])* pub $name: &'static str,)*
        }

        #[cfg(test)]
        impl Texts {
            fn each(&self) -> Vec<(&'static str, &'static str)> {
                vec![$((stringify!($name), self.$name)),*]
            }
        }
    };
}

texts! {
    /// Above every window.
    title,

    // The first page
    /// `{version}`
    install,
    /// `{installed}`, `{version}`
    update,
    /// `{version}`
    mend,
    about_install,
    /// What an installed copy has and a per-user copy does not.
    about_service,
    about_replacement,
    about_update,
    about_mend,
    privacy,
    for_all,
    for_me,
    for_me_note,
    start_update,
    start_mend,
    /// Below a button that needs one.
    administrator,
    update_check,

    // While it works
    installing,
    updating,
    mending,
    removing,
    replacing,
    copying,
    service,
    launcher,
    closing,
    starting,
    finishing,
    going_back,
    taking_away,
    /// Windows shows it when the user signs out meanwhile.
    stay_on,

    // Questions
    held_open,
    /// `{programs}`, `{file}`
    held_open_by,
    /// `{file}`
    held_open_by_unknown,
    try_again,
    stop,
    other_copy,
    other_copy_text,
    is_closed,
    app_stays,
    app_stays_text,
    wait_longer,
    open_task_manager,
    go_on,
    older,
    /// `{installed}`, `{version}`
    older_text,
    install_older,

    // At the end
    /// `{version}`
    installed,
    in_start_menu,
    close_other_first,
    /// `{version}`
    in_order,
    in_order_text,
    removed,
    /// `{folder}`
    data_stays,
    later,
    /// `{tool}`
    previous_is_gone,
    /// `{tool}`
    other_tool_stays,
    for_all_already,
    for_all_already_text,

    // What did not work
    not_installed,
    not_updated,
    not_mended,
    not_removed,
    not_replaced,
    not_given_back,
    nothing_changed,
    unfinished,
    /// The line that the user can type follows.
    by_hand,
    misuse,
    misuse_text,
    show_details,
    hide_details,

    // Why
    busy,
    no_administrator,
    /// `{message}`
    windows_says,
    /// `{version}`
    journal_of,
    journal_of_unknown,
    /// `{path}`
    not_ours,
    damaged,
    /// `{file}`
    blocked,
    service_is_silent,
    app_stayed,
    no_user,
    not_proven,
    package,
    not_local,
    too_old,
    /// `{installed}`
    newer_is_there,
    step_failed,
    only_installed,
    only_without_administrator,
    safe_mode,
    unusual_path,
    path_filter,
    policy,
    app_locker,
    /// `{tool}`
    other_tool,
}

impl Texts {
    /// The texts for a language of Windows, as `GetUserDefaultUILanguage` returns it. English if
    /// there are none.
    pub fn of(language: u16) -> &'static Self {
        /// The other bits are the country.
        const LANGUAGE: u16 = 0x3ff;
        let found = ALL
            .iter()
            .find(|texts| texts.language == language & LANGUAGE);
        found.unwrap_or(&ALL[0])
    }

    /// Puts the values into a text.
    pub fn fill(&self, text: &str, values: &[(&str, &str)]) -> String {
        let mut text = text.to_owned();
        for (name, value) in values {
            let name = format!("{{{name}}}");
            text = if self.from_right {
                // With these marks, dots and brackets beside a path stay where they belong.
                text.replace(&name, &format!("\u{200e}{value}\u{200e}"))
            } else {
                text.replace(&name, value)
            };
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<&str> {
        let parts = text.split('{').skip(1);
        let mut names: Vec<_> = parts.map(|part| part.split('}').next().unwrap()).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn every_language_says_the_same() {
        for texts in &ALL {
            for ((name, english), (_, text)) in ALL[0].each().into_iter().zip(texts.each()) {
                assert!(!text.is_empty(), "{name}");
                assert_eq!(names(text), names(english), "{name}");
                // A line that was broken in the source, or a word that was forgotten at its end.
                assert!(
                    !text.contains("  ") && text.trim() == text,
                    "{name}: {text}"
                );
                let is_translated = texts.language == ALL[0].language || text != english;
                assert!(is_translated, "{name} is still English");
            }
        }
    }

    #[test]
    fn a_text_from_the_right_has_letters_from_the_right() {
        for texts in &ALL {
            for (name, text) in texts.each() {
                let has_hebrew = text.contains(|letter| ('א'..='ת').contains(&letter));
                assert_eq!(has_hebrew, texts.from_right, "{name}: {text}");
            }
        }
    }

    #[test]
    fn the_language_counts_and_not_the_country() {
        assert_eq!(Texts::of(0x0c09).title, ALL[0].title);
        assert!(Texts::of(0x040d).from_right);
        // Finnish
        assert_eq!(Texts::of(0x040b).title, ALL[0].title);
    }

    #[test]
    fn a_path_keeps_its_place() {
        let text = "a {path}.";
        assert_eq!(ALL[0].fill(text, &[("path", r"C:\b")]), r"a C:\b.");
        let filled = Texts::of(0x040d).fill(text, &[("path", r"C:\b")]);
        assert_eq!(filled, "a \u{200e}C:\\b\u{200e}.");
    }
}
