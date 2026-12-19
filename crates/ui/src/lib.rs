//! The windows of Tasklumen.
//!
//! Nothing here calls Windows, so that the app, the tests and later the demo in the browser show the same
//! views.

// Lets the macros of GPUI find it under the name they expect.
extern crate gpui_kit as gpui;

pub use gpui_kit;

mod main_view;
mod now;
mod processes;
pub mod theme;

pub use main_view::{Gate, MainView, Page, Started};

gpui_kit::actions!(
    tasklumen,
    [
        /// Ctrl+F: into the search field (`system.md` 13).
        Search
    ]
);

/// The keys of the window. Call it once, after the library is set up.
pub fn init(cx: &mut gpui_kit::App) {
    cx.bind_keys([gpui_kit::KeyBinding::new(
        "ctrl-f",
        Search,
        Some(main_view::KEYS),
    )]);
}
pub use tasklumen_i18n::Texts;
