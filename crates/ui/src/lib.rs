//! The windows of Tasklumen.
//!
//! Nothing here calls Windows, so that the app, the tests and later the demo in the browser show the same
//! views.

// Lets the macros of GPUI find it under the name they expect.
extern crate gpui_kit as gpui;

pub use gpui_kit;

mod app_history;
mod assets;
mod copy;
mod details;
mod look_back;
mod main_view;
mod now;
mod performance;
mod processes;
mod services;
mod settings;
mod startup_apps;
pub mod theme;
mod users;

pub use assets::Assets;
pub use main_view::{Gate, MainView, Page, Started};

gpui_kit::actions!(
    tasklumen,
    [
        /// Ctrl+F: into the search field.
        Search,
        /// Ctrl+Tab: the next page.
        NextPage,
        /// Ctrl+Shift+Tab: the previous page.
        PreviousPage,
        /// Esc: closes the question, then clears the filter. It never closes the window.
        Cancel,
        /// The row above in a table.
        Up,
        /// The row below.
        Down,
        /// Home: the first row.
        First,
        /// End: the last row.
        Last,
        /// Page up.
        PageUp,
        /// Page down.
        PageDown,
        /// The arrow to the end side: opens an app.
        Open,
        /// The arrow to the start side: closes an app, or goes to it from one of its processes.
        Shut,
        /// Delete: the question before "End task".
        EndTask,
        /// Ctrl+C: the name and the PID.
        Copy,
        /// Enter in a question: its main button. In a menu: the entry that the keyboard is on.
        Confirm,
        /// Shift+F10: the menu of the selected row.
        ShowMenu,
        /// Alt+Left: from Look back to Now.
        Back,
    ]
);

/// The keys of the window (`system.md` 14). Call it once, after the library is set up.
pub fn init(cx: &mut gpui_kit::App) {
    use gpui_kit::KeyBinding;
    use main_view::{KEYS, MENU, QUESTION, TABLE};
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Search, Some(KEYS)),
        KeyBinding::new("ctrl-tab", NextPage, Some(KEYS)),
        KeyBinding::new("ctrl-shift-tab", PreviousPage, Some(KEYS)),
        KeyBinding::new("escape", Cancel, Some(KEYS)),
        KeyBinding::new("alt-left", Back, Some(KEYS)),
        KeyBinding::new("up", Up, Some(TABLE)),
        KeyBinding::new("down", Down, Some(TABLE)),
        KeyBinding::new("home", First, Some(TABLE)),
        KeyBinding::new("end", Last, Some(TABLE)),
        KeyBinding::new("pageup", PageUp, Some(TABLE)),
        KeyBinding::new("pagedown", PageDown, Some(TABLE)),
        KeyBinding::new("right", Open, Some(TABLE)),
        KeyBinding::new("left", Shut, Some(TABLE)),
        KeyBinding::new("delete", EndTask, Some(TABLE)),
        KeyBinding::new("ctrl-c", Copy, Some(TABLE)),
        KeyBinding::new("enter", Confirm, Some(QUESTION)),
        KeyBinding::new("shift-f10", ShowMenu, Some(TABLE)),
        KeyBinding::new("up", Up, Some(MENU)),
        KeyBinding::new("down", Down, Some(MENU)),
        KeyBinding::new("home", First, Some(MENU)),
        KeyBinding::new("end", Last, Some(MENU)),
        KeyBinding::new("enter", Confirm, Some(MENU)),
        KeyBinding::new("space", Confirm, Some(MENU)),
    ]);
}
pub use tasklumen_i18n::Texts;
