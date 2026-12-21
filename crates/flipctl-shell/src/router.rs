//! Which screen is showing.
//!
//! Rust decides and the window is told; the window is never asked. Reading the
//! screen back from Slint made the view a second owner of the shell's state, and
//! every screen change has to come through here for the router to be the first.

use flipper_ui::ui::{Root, Screen};

pub(crate) struct Router {
    at: Screen,
}

impl Router {
    /// On the screen the window starts on.
    pub(crate) fn new() -> Self {
        Self { at: Screen::Idle }
    }

    /// The screen showing.
    pub(crate) fn at(&self) -> Screen {
        self.at
    }

    /// Show `screen`, and tell the window.
    pub(crate) fn show(&mut self, root: &Root, screen: Screen) {
        self.at = screen;
        root.set_screen(screen);
    }
}
