//! Windows of apps: which there are, which do not respond, and which app is in front.

use super::{GroupId, Mono, ProcId, Sig};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowSample {
    /// Every window with a title that a person can see or bring back.
    pub tops: Vec<TopWindow>,
    pub hung: Vec<HungWindow>,
    /// The app that the user works with. `None`: there was none in the last minutes, or it has ended.
    pub focus: Option<FocusApp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopWindow {
    /// The handle. It is valid only as long as the window exists.
    pub hwnd: isize,
    /// The app behind the window. For a packaged app this is not the process of the frame.
    pub id: ProcId,
    /// Only for the screen: it can hold private text.
    pub title: Arc<str>,
    pub flags: WindowFlags,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowFlags {
    /// A small helper window, such as a palette.
    pub tool: bool,
    /// It belongs to another window, as a dialog does.
    pub owned: bool,
    pub minimized: bool,
}

/// A window that does not react to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HungWindow {
    pub id: ProcId,
    pub group: GroupId,
    /// Since when it has been seen like this.
    pub since: Mono,
    /// A debugger stopped the process. Unknown counts as no.
    pub debugged: Sig<bool>,
    pub minimized: bool,
}

/// The last app in front that is neither the desktop nor Tasklumen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusApp {
    pub proc: ProcId,
    pub group: GroupId,
    /// When it was last seen in front.
    pub last_front: Mono,
    /// It is in front now. `false` while Tasklumen, the desktop or the lock screen is.
    pub in_front: bool,
}
