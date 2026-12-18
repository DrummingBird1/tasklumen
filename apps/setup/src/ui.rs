//! How setup talks to the user while it works. The window is in [`crate::win::window`].

use crate::system::{Doing, Question};

pub trait Ui {
    /// No window and no question.
    fn is_silent(&self) -> bool;
    fn doing(&self, what: Doing);
    fn ask(&self, question: Question) -> bool;
}

/// For scripts, for winget, and for a part of the work that another setup waits for.
pub struct Silent;

impl Ui for Silent {
    fn is_silent(&self) -> bool {
        true
    }

    fn doing(&self, _: Doing) {}

    fn ask(&self, _: Question) -> bool {
        false
    }
}
