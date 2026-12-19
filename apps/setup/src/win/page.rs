//! The first page: what setup will do, and for whom.

use super::dialog::{Handler, Page, Window, show};
use crate::args::{AS_ADMINISTRATOR, Choice, Scope};
use crate::journal::number;
use crate::texts::Texts;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::thread;
use tasklumen_ipc::version::AppVersion;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::folders::system32;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::shell::{self, Speed, start_as_user};

const PRIVACY_POLICY: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/PRIVACY.md");

const FOR_ALL: usize = 0;
/// A copy for one user cannot remove itself yet: its entry in the settings of Windows starts
/// `tasklumen.exe --uninstall`, which the app does not have. Until it does the page offers only the
/// copy for everybody. `--user` on the command line still makes the other one.
const OFFERS_COPY_FOR_ME: bool = false;
/// The app does not look for new versions yet, so setup does not ask whether it may and writes no
/// answer. A first install asks only once: when the check comes, the app asks those who were never
/// asked.
const ASKS_ABOUT_UPDATES: bool = false;

pub enum Decision {
    /// The user has closed the window.
    Nothing,
    /// This program does it.
    Here(Choice),
    /// A second start of this program does it, with the rights of an administrator.
    Elsewhere(Process),
}

/// Asks the user what to do. `installed` is the version that everybody on this PC has.
///
/// The administrator is asked for while the page is open. So after a no the user is where he was.
pub fn decide(
    texts: &'static Texts,
    own: &AppVersion,
    installed: Option<&AppVersion>,
    program: &Path,
    is_elevated: bool,
) -> Result<Decision> {
    let versions = |text| {
        let installed = installed.map_or("", AppVersion::as_str);
        texts.fill(text, &[("installed", installed), ("version", own.as_str())])
    };
    let (head, mut text, first) = match installed {
        None => (
            versions(texts.install),
            vec![
                texts.about_install,
                texts.about_service,
                texts.about_replacement,
            ],
            texts.for_all,
        ),
        Some(installed) if installed == own => (
            versions(texts.mend),
            vec![texts.about_mend],
            texts.start_mend,
        ),
        Some(installed) if number(installed) < number(own) => (
            versions(texts.update),
            vec![texts.about_update],
            texts.start_update,
        ),
        // The question whether the older one is really wanted comes later.
        Some(_) => (
            versions(texts.install),
            vec![texts.about_update],
            texts.for_all,
        ),
    };
    let link = format!("<a href=\"privacy\">{}</a>", texts.privacy);
    text.push(&link);
    let text = text.join("\n\n");
    let mut buttons = vec![if is_elevated {
        first.to_owned()
    } else {
        format!("{first}\n{}", texts.administrator)
    }];
    if installed.is_none() && OFFERS_COPY_FOR_ME {
        buttons.push(format!("{}\n{}", texts.for_me, texts.for_me_note));
    }
    let page = Page {
        has_links: true,
        buttons: &buttons,
        can_cancel: true,
        // Nobody is asked twice.
        check_box: (installed.is_none() && ASKS_ABOUT_UPDATES)
            .then_some((texts.update_check, true)),
        ..Page::new(texts, &head, &text)
    };
    let first = First {
        program,
        is_elevated,
        update_check: Cell::new((installed.is_none() && ASKS_ABOUT_UPDATES).then_some(true)),
        is_asking: Cell::new(false),
        elsewhere: RefCell::default(),
    };
    let button = show(None, &page, &first)?;
    if let Some(started) = first.elsewhere.take() {
        return started.map(Decision::Elsewhere);
    }
    Ok(match button {
        None => Decision::Nothing,
        Some(FOR_ALL) => Decision::Here(first.choice(Scope::Machine)),
        Some(_) => Decision::Here(first.choice(Scope::User)),
    })
}

struct First<'a> {
    program: &'a Path,
    is_elevated: bool,
    /// `None`: there is no check box.
    update_check: Cell<Option<bool>>,
    /// Windows asks for an administrator. The page may get another click meanwhile.
    is_asking: Cell<bool>,
    elsewhere: RefCell<Option<Result<Process>>>,
}

impl First<'_> {
    fn choice(&self, scope: Scope) -> Choice {
        Choice {
            scope: Some(scope),
            update_check: self.update_check.get(),
        }
    }
}

impl Handler for First<'_> {
    fn shown(&self, window: Window) {
        if !self.is_elevated {
            window.needs_administrator(FOR_ALL);
        }
    }

    fn checked(&self, is_checked: bool) {
        self.update_check.set(Some(is_checked));
    }

    fn pressed(&self, window: Window, button: usize) -> bool {
        if self.is_asking.get() {
            return false;
        }
        if self.is_elevated || button != FOR_ALL {
            return true;
        }
        self.is_asking.set(true);
        let mut words = self.choice(Scope::Machine).words();
        words.push(AS_ADMINISTRATOR);
        let started = Process::start_as_administrator(self.program, &words, Some(window.handle()));
        self.is_asking.set(false);
        let started = started.transpose();
        let closes = started.is_some();
        *self.elsewhere.borrow_mut() = started;
        closes
    }

    fn link(&self) {
        // Finding the shell and starting a program takes a moment.
        let _ = thread::Builder::new().spawn(open_privacy_policy);
    }
}

/// Explorer gives the address to the browser of the user. This program may have the rights of an
/// administrator, and then a browser must not get them.
fn open_privacy_policy() -> Result<()> {
    let mut explorer = system32()?;
    explorer.set_file_name("explorer.exe");
    start_as_user(&shell::find(), &explorer, &[PRIVACY_POLICY], Speed::Normal).map(drop)
}
