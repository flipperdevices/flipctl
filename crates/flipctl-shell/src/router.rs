//! Which screen is showing, and where Back from each overlay goes.
//!
//! Rust decides and the window is told; the window is never asked. Reading the
//! screen back from Slint made the view a second owner of the shell's state, and
//! every screen change has to come through here for the router to be the first.
//!
//! Three things cover a screen of ours without being a place of their own: a hosted
//! app, the deck, and the keyboard an app asks for. Each goes back to a screen it
//! remembers, and those are kept here, beside the screen they lead to.

use flipper_ui::ui::{Root, Screen};

pub(crate) struct Router {
    at: Screen,
    /// The screen an app was started from, which is where Back goes: from an app, or
    /// from the deck opened over it. Never the deck itself, which is not a place the
    /// user was.
    app_from: Screen,
    /// The screen the deck was opened over, to go back to when it is dismissed.
    /// Dismissing a deck undoes opening it and nothing else.
    deck_over: Screen,
    /// The screen an app's keyboard went up over.
    #[cfg(feature = "wayland")]
    kb_over: Screen,
}

impl Router {
    /// On the screen the window starts on.
    pub(crate) fn new() -> Self {
        Self {
            at: Screen::Idle,
            app_from: Screen::Apps,
            deck_over: Screen::Menu,
            #[cfg(feature = "wayland")]
            kb_over: Screen::Apps,
        }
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

    /// Where Back from an app goes.
    pub(crate) fn app_from(&self) -> Screen {
        self.app_from
    }

    /// An app is being started, or brought to the front, from `screen`.
    pub(crate) fn launching_from(&mut self, screen: Screen) {
        self.app_from = screen;
    }

    /// Back out of an app, or out of anything that stood in for it: its install log,
    /// or a deck left with no cards.
    pub(crate) fn back_from_app(&mut self, root: &Root) {
        self.show(root, self.app_from);
    }

    /// The screen dismissing the deck lands on.
    pub(crate) fn deck_over(&self) -> Screen {
        self.deck_over
    }

    /// Open the deck over what is showing. Over the install log or the deck itself
    /// it remembers where the app was started from instead: Back from the deck is
    /// the way out, and must not land back inside what it was opened over.
    pub(crate) fn open_deck(&mut self, root: &Root) {
        self.deck_over = match self.at {
            Screen::AppLog | Screen::Switcher => self.app_from,
            other => other,
        };
        self.show(root, Screen::Switcher);
    }

    /// Open the deck from an app in front. It opens over where the app was started
    /// from, not over the app.
    #[cfg(feature = "wayland")]
    pub(crate) fn open_deck_from_app(&mut self, root: &Root) {
        self.deck_over = self.app_from;
        self.show(root, Screen::Switcher);
    }

    /// Dismiss the deck. A question that was waiting when it opened is still
    /// waiting, so that comes back instead, wherever it was asked.
    pub(crate) fn close_deck(&mut self, root: &Root, question_waiting: bool) {
        self.show(root, if question_waiting { Screen::Apps } else { self.deck_over });
    }

    /// A hosted app's card was chosen: our own screen goes back to the one behind the
    /// deck, and Back from the app goes there too, not where the app happened to be
    /// started an hour ago.
    #[cfg(feature = "wayland")]
    pub(crate) fn front_from_deck(&mut self, root: &Root) {
        self.app_from = self.deck_over;
        self.show(root, self.deck_over);
    }

    /// An app asked for text: the keyboard goes up over whatever is showing.
    #[cfg(feature = "wayland")]
    pub(crate) fn open_app_keyboard(&mut self, root: &Root) {
        self.kb_over = self.at;
        self.show(root, Screen::TextInput);
    }

    /// The app's keyboard is put away. Our own screen goes back to the one it was
    /// over, unless something else has changed it since.
    #[cfg(feature = "wayland")]
    pub(crate) fn close_app_keyboard(&mut self, root: &Root) {
        if self.at == Screen::TextInput {
            self.show(root, self.kb_over);
        }
    }
}
