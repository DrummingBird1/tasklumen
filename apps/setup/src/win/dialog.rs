//! The task dialog of Windows. It looks after the size, the contrast, the keyboard and screen
//! readers, and for a language that is written from the right it puts everything on the other side.
//!
//! It needs version 6 of the common controls, which only the finished program asks for in its
//! manifest. So no unit test may come here: the program of the tests would not even start.

use crate::message::Icon;
use crate::texts::Texts;
use std::cell::{Cell, OnceCell};
use tasklumen_ipc::win::error::{Context, Result};
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, S_FALSE, S_OK, WPARAM};
use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows::Win32::UI::Controls::{
    TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS, TASKDIALOG_FLAGS, TASKDIALOG_MESSAGES,
    TASKDIALOG_NOTIFICATIONS, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TD_ERROR_ICON,
    TD_INFORMATION_ICON, TD_WARNING_ICON, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON, TDE_CONTENT,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_ENABLE_HYPERLINKS,
    TDF_POSITION_RELATIVE_TO_WINDOW, TDF_RTL_LAYOUT, TDF_SHOW_MARQUEE_PROGRESS_BAR,
    TDF_USE_COMMAND_LINKS, TDF_VERIFICATION_FLAG_CHECKED, TDM_CLICK_BUTTON, TDM_ENABLE_BUTTON,
    TDM_NAVIGATE_PAGE, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, TDM_SET_ELEMENT_TEXT,
    TDM_SET_PROGRESS_BAR_MARQUEE, TDN_BUTTON_CLICKED, TDN_CREATED, TDN_HYPERLINK_CLICKED,
    TDN_TIMER, TDN_VERIFICATION_CLICKED, TaskDialogIndirect,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    IDCLOSE, SendMessageW, WM_NCDESTROY, WM_QUERYENDSESSION,
};
use windows::core::{BOOL, HRESULT, PCWSTR};

/// What a window shows.
#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub texts: &'static Texts,
    pub icon: Icon,
    pub head: &'a str,
    pub text: &'a str,
    /// `text` has links: `<a href="...">...</a>`. Then nothing in it may come from another program.
    pub has_links: bool,
    /// Big ones, one below the other. The first line is the name of the button, and the second one
    /// explains it. If there are none the window has the button "Close".
    pub buttons: &'a [String],
    /// With the button "Cancel".
    pub can_cancel: bool,
    /// With its tick or without it.
    pub check_box: Option<(&'a str, bool)>,
    /// Hidden until the user wants to read it.
    pub details: Option<&'a str>,
    /// As wide as a command for a terminal, so that it stays on one line.
    pub is_wide: bool,
    /// Work is going on. A bar moves, nobody can close the window, and Windows asks the user
    /// before it ends this program.
    pub is_busy: bool,
}

impl<'a> Page<'a> {
    pub fn new(texts: &'static Texts, head: &'a str, text: &'a str) -> Self {
        Self {
            texts,
            icon: Icon::Nothing,
            head,
            text,
            has_links: false,
            buttons: &[],
            can_cancel: false,
            check_box: None,
            details: None,
            is_wide: false,
            is_busy: false,
        }
    }
}

/// What a window does beside waiting for a button. Windows calls this on the thread of the window,
/// also while another window is open on top of it.
pub trait Handler {
    fn shown(&self, _: Window) {}

    /// About five times in a second while the page is busy.
    fn tick(&self, _: Window) {}

    /// The number of a big button. Returns whether the window closes.
    fn pressed(&self, _: Window, _: usize) -> bool {
        true
    }

    /// The user has set the tick in the check box, or has taken it away.
    fn checked(&self, _: bool) {}

    fn link(&self) {}
}

/// Only waits for a button.
impl Handler for () {}

/// Shows a window until a button closes it, and returns the number of the big button. `None`:
/// "Close", "Cancel" or the cross of the window.
///
/// The window belongs to `owner`, which cannot be used meanwhile.
pub fn show(owner: Option<Window>, page: &Page, handler: &dyn Handler) -> Result<Option<usize>> {
    let state = State {
        handler,
        owner: owner.map(|window| window.handle),
        is_busy: Cell::new(page.is_busy),
        stay_on: Wide::new(page.texts.stay_on)?,
        later: OnceCell::new(),
    };
    let prepared = Prepared::new(page, &state)?;
    let mut button = 0;
    // The handler knows this already. But if nobody wants it here, Windows disables the check box.
    let mut is_checked = BOOL::default();
    // SAFETY: the structure has its size, and everything that it points to lives in `prepared` and
    // in `state` until the call returns. So do both results.
    unsafe {
        TaskDialogIndirect(
            &raw const prepared.config,
            Some(&raw mut button),
            None,
            Some(&raw mut is_checked),
        )
    }
    .context("open a window")?;
    Ok(number(button))
}

/// What belongs to a window as long as it is there.
struct State<'a> {
    handler: &'a dyn Handler,
    owner: Option<HWND>,
    is_busy: Cell<bool>,
    stay_on: Wide,
    /// The second page. Nobody says when Windows does not read it any more.
    later: OnceCell<Prepared>,
}

/// In the units of dialogs, which grow with the letters. Enough for the longest command that setup
/// shows.
const WIDE: u32 = 400;

/// The first two numbers belong to the buttons of Windows itself.
const FIRST_BUTTON: i32 = 100;

fn id(button: usize) -> i32 {
    i32::try_from(button).map_or(0, |button| FIRST_BUTTON.saturating_add(button))
}

fn number(id: i32) -> Option<usize> {
    usize::try_from(id.checked_sub(FIRST_BUTTON)?).ok()
}

/// A page in the form that Windows wants.
struct Prepared {
    config: TASKDIALOGCONFIG,
    /// `config` points into both. What they hold stays where it is when this is moved.
    _buttons: Vec<TASKDIALOG_BUTTON>,
    _texts: Vec<Wide>,
}

impl Prepared {
    /// Must not be used after `state` is gone.
    fn new(page: &Page, state: &State) -> Result<Self> {
        let mut texts = Vec::new();
        let mut text = |text: &str| -> Result<PCWSTR> {
            let text = Wide::new(text)?;
            let pointer = text.pcwstr();
            texts.push(text);
            Ok(pointer)
        };
        let mut buttons = Vec::new();
        for (number, button) in page.buttons.iter().enumerate() {
            buttons.push(TASKDIALOG_BUTTON {
                nButtonID: id(number),
                pszButtonText: text(button)?,
            });
        }
        let mut config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: state.owner.unwrap_or_default(),
            dwFlags: flags(page),
            dwCommonButtons: common_buttons(page),
            pszWindowTitle: text(page.texts.title)?,
            Anonymous1: TASKDIALOGCONFIG_0 {
                pszMainIcon: match page.icon {
                    Icon::Nothing => PCWSTR::null(),
                    Icon::Good => TD_INFORMATION_ICON,
                    Icon::Warning => TD_WARNING_ICON,
                    Icon::Error => TD_ERROR_ICON,
                },
            },
            pszMainInstruction: text(page.head)?,
            pszContent: text(page.text)?,
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            // 0: Windows chooses.
            cxWidth: if page.is_wide { WIDE } else { 0 },
            pfCallback: Some(callback),
            lpCallbackData: std::ptr::from_ref(state) as isize,
            ..Default::default()
        };
        if let Some((label, _)) = page.check_box {
            config.pszVerificationText = text(label)?;
        }
        if let Some(details) = page.details {
            config.pszExpandedInformation = text(details)?;
            config.pszCollapsedControlText = text(page.texts.show_details)?;
            config.pszExpandedControlText = text(page.texts.hide_details)?;
        }
        Ok(Self {
            config,
            _buttons: buttons,
            _texts: texts,
        })
    }
}

fn flags(page: &Page) -> TASKDIALOG_FLAGS {
    let mut flags = TDF_POSITION_RELATIVE_TO_WINDOW;
    for (is_wanted, flag) in [
        (page.texts.from_right, TDF_RTL_LAYOUT),
        (page.has_links, TDF_ENABLE_HYPERLINKS),
        (!page.buttons.is_empty(), TDF_USE_COMMAND_LINKS),
        (
            matches!(page.check_box, Some((_, true))),
            TDF_VERIFICATION_FLAG_CHECKED,
        ),
        (page.is_busy, TDF_CALLBACK_TIMER),
        (page.is_busy, TDF_SHOW_MARQUEE_PROGRESS_BAR),
        // The cross and Escape.
        (!page.is_busy, TDF_ALLOW_DIALOG_CANCELLATION),
    ] {
        if is_wanted {
            flags |= flag;
        }
    }
    flags
}

fn common_buttons(page: &Page) -> TASKDIALOG_COMMON_BUTTON_FLAGS {
    if page.can_cancel {
        TDCBF_CANCEL_BUTTON
    } else if page.buttons.is_empty() {
        TDCBF_CLOSE_BUTTON
    } else {
        TASKDIALOG_COMMON_BUTTON_FLAGS::default()
    }
}

/// Windows calls this when something happens in a window of [`show`].
unsafe extern "system" fn callback(
    window: HWND,
    event: u32,
    wparam: WPARAM,
    _: LPARAM,
    data: isize,
) -> HRESULT {
    // SAFETY: this is the address that `Prepared::new` has put there. `show` keeps the state until
    // the window is gone, and nobody changes it but through its cells.
    let state = unsafe { &*(data as *const State) };
    let window = Window {
        handle: window,
        state,
    };
    let stays = match TASKDIALOG_NOTIFICATIONS(event as i32) {
        TDN_CREATED => {
            if state.is_busy.get() {
                window.begin_to_be_busy();
            }
            state.handler.shown(window);
            false
        }
        TDN_TIMER => {
            state.handler.tick(window);
            false
        }
        TDN_VERIFICATION_CLICKED => {
            state.handler.checked(wparam.0 != 0);
            false
        }
        TDN_HYPERLINK_CLICKED => {
            state.handler.link();
            false
        }
        TDN_BUTTON_CLICKED => {
            let button = number(wparam.0 as i32);
            state.is_busy.get()
                || button.is_some_and(|button| !state.handler.pressed(window, button))
        }
        _ => false,
    };
    if stays { S_FALSE } else { S_OK }
}

/// A window that is open. It is always used on its own thread.
#[derive(Clone, Copy)]
pub struct Window<'a> {
    handle: HWND,
    state: &'a State<'a>,
}

impl Window<'_> {
    /// For a question of Windows that belongs to this window.
    pub fn handle(self) -> HWND {
        self.handle
    }

    pub fn set_text(self, text: &str) {
        // If it fails the old text stays, and the work goes on.
        if let Ok(text) = Wide::new(text) {
            let element = TDE_CONTENT.0 as usize;
            self.send(TDM_SET_ELEMENT_TEXT, element, text.pcwstr().0 as isize);
        }
    }

    /// Puts the shield of Windows on a button, because an administrator will be asked for.
    pub fn needs_administrator(self, button: usize) {
        self.send(
            TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE,
            id(button) as usize,
            1,
        );
    }

    /// The work is done, and from now on the window shows this page. Once only.
    pub fn go_to(self, page: &Page) -> Result<()> {
        let prepared = Prepared::new(page, self.state)?;
        let prepared = self.state.later.get_or_init(|| prepared);
        self.be_busy_no_more();
        self.send(TDM_NAVIGATE_PAGE, 0, &raw const prepared.config as isize);
        Ok(())
    }

    /// The work is done, and there is nothing to say.
    pub fn close(self) {
        self.be_busy_no_more();
        self.enable_close(true);
        self.send(TDM_CLICK_BUTTON, IDCLOSE.0 as usize, 0);
    }

    fn begin_to_be_busy(self) {
        self.enable_close(false);
        self.send(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
        // If one of them fails, a sign-out is like a power cut.
        // SAFETY: the window belongs to this thread and is open, and the text ends with a 0.
        let _ = unsafe { ShutdownBlockReasonCreate(self.handle, self.state.stay_on.pcwstr()) };
        // SAFETY: the window belongs to this thread and is open. The function needs no data, and
        // takes itself away before the window is gone.
        let _ = unsafe { SetWindowSubclass(self.handle, Some(stay_on), 0, 0) };
    }

    fn be_busy_no_more(self) {
        if self.state.is_busy.replace(false) {
            // SAFETY: the window belongs to this thread and is open.
            let _ = unsafe { ShutdownBlockReasonDestroy(self.handle) };
            // SAFETY: as above.
            let _ = unsafe { RemoveWindowSubclass(self.handle, Some(stay_on), 0) };
        }
    }

    fn enable_close(self, is_enabled: bool) {
        self.send(TDM_ENABLE_BUTTON, IDCLOSE.0 as usize, is_enabled.into());
    }

    /// If `lparam` is an address, it must be one that the message may read during the call.
    fn send(self, message: TASKDIALOG_MESSAGES, wparam: usize, lparam: isize) {
        // SAFETY: the callers above, which are all, give an address only to messages that want one,
        // and to something that outlives the call.
        unsafe {
            SendMessageW(
                self.handle,
                message.0 as u32,
                Some(WPARAM(wparam)),
                Some(LPARAM(lparam)),
            )
        };
    }
}

/// Windows asks every window before the user signs out. When it gets a no, it shows the user our
/// reason, and he decides.
unsafe extern "system" fn stay_on(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_QUERYENDSESSION => return LRESULT(0),
        WM_NCDESTROY => {
            // SAFETY: Windows calls this on the thread of the window, and the window is still there.
            let _ = unsafe { RemoveWindowSubclass(window, Some(stay_on), id) };
        }
        _ => {}
    }
    // SAFETY: this is the message that Windows has given to us, with everything as it was.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}
