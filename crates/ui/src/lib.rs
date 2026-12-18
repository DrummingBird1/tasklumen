//! The windows of Tasklumen.
//!
//! Nothing here calls Windows, so that the app, the tests and later the demo in the browser show the same
//! views.

// Lets the macros of GPUI find it under the name they expect.
extern crate gpui_kit as gpui;

pub use gpui_kit;

mod main_view;
mod now;
<<<<<<< HEAD
mod processes;
=======
>>>>>>> origin/main
pub mod theme;

pub use main_view::{Gate, MainView, Page, Started};
pub use tasklumen_i18n::Texts;
