//! The card switcher: taking a picture of a screen, and going back to one.

use crate::apps::MANAGER_TITLE;
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::{Key, Turn};
#[cfg(feature = "device")]
use crate::wifi;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(feature = "device")]
use std::time::{Duration, Instant};

/// Go back to a card: an app takes the keys, one of our screens is navigated to.
/// The screen to show, if there is one, is the caller's to show.
///
/// Both live in the same stack, so the switcher does not have to know the
/// difference; this is the one place that does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_card(
    screen: &flipper_ui::ui::Root,
    recents: &mut flipper_ui::switcher::Recents,
    stack: &mut Vec<(&'static menu::Menu, i32, i32)>,
    name: &str,
    kind: flipper_ui::switcher::Kind,
    net: &flipper_ui::net::Net,
) -> Option<flipper_ui::ui::Screen> {
    use flipper_ui::ui::Screen;
    if kind == flipper_ui::switcher::Kind::App {
        // An app's card is answered where its session is, by the compositor host or
        // by the console. Reaching here means the process is gone: the app was
        // started and is still waiting on a question, so going back to it means
        // going back to where the question is, which is the list.
        recents.open(name, flipper_ui::switcher::Kind::App);
        return Some(Screen::Apps);
    }
    if name == MANAGER_TITLE {
        // The list itself is redrawn by the housekeeping pass, which is where every
        // other route back into the manager leaves it too. Settings goes under it,
        // so Close lands where walking in would have.
        recents.open(name, kind);
        stack.truncate(1);
        stack.push((&menu::SETTINGS, 0, 0));
        return Some(Screen::Manager);
    }
    let Some(menu) = menu::card_menu(name) else {
        eprintln!("switcher       no screen called {name}");
        recents.close(name);
        return None;
    };
    recents.open(name, kind);
    // Back out to the main menu first, so the trail reads the same as it would
    // have if the user had walked here.
    stack.truncate(1);
    stack.push((menu, 0, 0));
    menu::apply_menu(screen, menu, net);
    Some(Screen::Menu)
}

/// This decides both what gets photographed and where the switcher's focus starts,
/// and those two have to agree or the stack lies about what you were doing.
/// The card name for one of our own screens, when that is where the user is.
pub(crate) fn open_screen(
    screen: flipper_ui::ui::Screen,
    stack: &[(&'static menu::Menu, i32, i32)],
) -> Option<&'static str> {
    // The manager is a card of its own rather than a menu, so it is named here
    // rather than found in the stack. Its info page counts as being on it: the
    // card leads back to the app you were reading about.
    if matches!(screen, flipper_ui::ui::Screen::Manager | flipper_ui::ui::Screen::ManagerInfo) {
        return Some(MANAGER_TITLE);
    }
    if screen != flipper_ui::ui::Screen::Menu {
        return None;
    }
    stack
        .last()
        .map(|(menu, _, _)| *menu)
        .filter(|menu| menu::is_card_menu(menu))
        .map(|menu| menu.title)
}

/// Which card the panel is showing, if any.
///
/// An app whose question is on screen first, then one of our tracked screens. The
/// apps themselves are hosted, and the one in front is known where the sessions
/// are.
pub(crate) fn front_card(
    pending: Option<&str>,
    screen_card: Option<&'static str>,
) -> Option<String> {
    if let Some(name) = pending {
        return Some(name.to_string());
    }
    screen_card.map(str::to_string)
}

/// Keep the panel as the thumbnail of whatever card is in front.
///
/// Called wherever the front changes, and once a second while it does not: a
/// card's picture is what the user last saw of it, and a card with no picture is a
/// white rectangle with a name on it.
pub(crate) fn stash_front(
    recents: &mut flipper_ui::switcher::Recents,
    front: Option<String>,
    frame: &[flipper_ui::pixel::Gray8],
) {
    if let Some(name) = front {
        recents.snapshot(&name, snapshot_of(frame));
    }
}

/// The panel as it stands, kept as a card's thumbnail.
pub(crate) fn snapshot_of(frame: &[flipper_ui::pixel::Gray8]) -> flipper_ui::switcher::Snapshot {
    std::sync::Arc::new(frame.iter().map(|p| p.0).collect())
}

/// A greyscale frame as an image Slint can draw.
pub(crate) fn grey_image(grey: &[u8], w: u16, h: u16) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(u32::from(w), u32::from(h));
    for (px, v) in buffer.make_mut_slice().iter_mut().zip(grey.iter()) {
        *px = slint::Rgb8Pixel { r: *v, g: *v, b: *v };
    }
    slint::Image::from_rgb8(buffer)
}

/// The question the USB-C port asks, about the port as it was read.
/// One card, with its picture converted once and kept.
///
/// The cache holds the snapshot itself rather than its address. It used to key on
/// `Arc::as_ptr`, which is a bug with a memorable signature: when a snapshot is
/// dropped the allocator hands the same 36KB block to the next one, so a brand new
/// frame matched the entry holding the *previous* picture. A clock's seconds jumped
/// about and a game's card looped through a handful of old frames, for as long as the
/// addresses kept being recycled, which at ten cards a second is always. Holding the
/// `Arc` keeps the address alive, so identity means what it says.
pub(crate) fn card_of(
    p: &flipper_ui::switcher::Placed,
    cache: &mut Vec<(flipper_ui::switcher::Snapshot, slint::Image)>,
) -> flipper_ui::ui::SwitchCard {
    use flipper_ui::theme::{PANEL_H, PANEL_W};

    let image = match p.snapshot.as_ref() {
        Some(grey) => {
            if let Some((_, image)) =
                cache.iter().find(|(held, _)| std::sync::Arc::ptr_eq(held, grey))
            {
                image.clone()
            } else {
                let image = grey_image(grey, PANEL_W, PANEL_H);
                // A couple of cards' worth is all that is ever live; anything
                // older belongs to a snapshot nothing points at any more.
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                cache.push((grey.clone(), image.clone()));
                image
            }
        }
        None => slint::Image::default(),
    };

    flipper_ui::ui::SwitchCard {
        name: p.name.as_str().into(),
        x: p.state.x as f32,
        y: p.state.y as f32,
        w: p.state.w as f32,
        h: p.state.h as f32,
        r_tl: p.state.r_tl as f32,
        r_tr: p.state.r_tr as f32,
        r_bl: p.state.r_bl as f32,
        r_br: p.state.r_br as f32,
        alpha: p.alpha,
        pos_clamped: p.pos_clamped,
        image,
        image_alpha: p.image_alpha,
        img_x: p.img_x as f32,
        img_y: p.img_y as f32,
        deep: p.deep,
        killing: p.killing,
    }
}

/// The app switcher, and what the loop keeps between its sessions.
pub(crate) struct Deck {
    /// The switcher's own stack, which outlives any one switcher session, and the
    /// session itself while it is open.
    pub(crate) recents: flipper_ui::switcher::Recents,
    pub(crate) switcher: Option<flipper_ui::switcher::Switcher>,
    /// Snapshots turned into images, keyed by the buffer they came from: an
    /// animation asks for the same four images thirty times a second, and building
    /// them each time would allocate a megabyte a frame for nothing.
    pub(crate) card_images: Vec<(flipper_ui::switcher::Snapshot, slint::Image)>,
    /// The screen the deck was opened over, to go back to when it is dismissed.
    /// Leaving always landed on the menu, which is a level above the Apps list and so
    /// not where the user was: dismissing a deck should undo opening it and nothing
    /// else.
    pub(crate) before_switcher: flipper_ui::ui::Screen,
    /// The screen an app was started from, which is where Back goes: from an app, or
    /// from the deck opened over it. Never the deck itself, which is not a place the
    /// user was.
    pub(crate) launched_from: flipper_ui::ui::Screen,
    /// A key whose release belongs to nobody: the one that opened the deck.
    ///
    /// The deck acts on releases, so the release of the very press that opened it
    /// was arriving as "choose the focused card", and one Tab both opened the deck
    /// and relaunched what was already in front. Every complaint today about the
    /// switcher hanging or landing in the wrong place came from that.
    pub(crate) swallow_release: Option<flipper_ui::FlipperKey>,
    /// Whether the switcher's cards need handing over again. Slint compares a
    /// scalar but not a model, so a fresh model every pass marks the whole window
    /// dirty every pass: opening the switcher pinned the panel at its frame cap
    /// and 18% of a core while nothing moved.
    pub(crate) dirty: bool,
    /// When the card in front was last photographed. Cards are refreshed as the
    /// user works, not only when they switch away, so opening the switcher shows
    /// what each app is doing now rather than what it was doing when it lost focus.
    pub(crate) card_stash: std::time::Instant,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// The keyboard is the one screen that cares when a key is let go: a
    /// held OK on the shift key latches caps lock.
    pub(crate) fn release_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        if self.deck.swallow_release == Some(event.key) {
            self.deck.swallow_release = None;
            return Key::Taken;
        }
        if let Some(sw) = self.deck.switcher.as_mut() {
            self.deck.dirty = true;
            match sw.key(event.key) {
                Some(flipper_ui::switcher::Action::Close) => {
                    eprintln!("switcher       closing back to {:?}", self.deck.before_switcher);
                    self.deck.switcher = None;
                    // Back to the screen the deck was opened over. Nothing is
                    // focused and the recents order is untouched, so every app
                    // that was running still is, one Tab away. A question that
                    // was waiting when the deck opened is still waiting, so that
                    // comes back instead, wherever it was asked.
                    self.router.show(
                        &self.screen,
                        if (self.deps_view.stage.is_some() && !self.deps_view.detached)
                            || self.modal.dialog.is_some()
                        {
                            Screen::Apps
                        } else {
                            self.deck.before_switcher
                        },
                    );
                }
                Some(flipper_ui::switcher::Action::Launch(name, kind)) => {
                    self.deck.switcher = None;
                    // A card for an app that is still being installed has nothing to
                    // launch: what it leads back to is the log.
                    if self.deps_view.stage.is_some() && self.pending_app() == Some(name.as_str()) {
                        self.deps_view.detached = false;
                        eprintln!("app            back to the install log (card)");
                        return Key::Taken;
                    }
                    if let Some(to) = launch_card(
                        &self.screen,
                        &mut self.deck.recents,
                        &mut self.nav.stack,
                        &name,
                        kind,
                        &self.net_now,
                    ) {
                        self.router.show(&self.screen, to);
                    }
                    self.mgr.dirty |= name == MANAGER_TITLE;
                }
                Some(flipper_ui::switcher::Action::Kill(name, _)) => {
                    // Dropping the session signals the app's process group, so a
                    // game and the self that launched it go together. The host
                    // compositor stays up for the other apps, so its output and
                    // workspace are handed back separately, just below.
                    #[cfg(feature = "wayland")]
                    if let Some(at) = self.hosting.wl_apps.iter().position(|a| a.name == name) {
                        let gone = self.hosting.wl_apps.remove(at);
                        // The output goes back to the host rather than being
                        // abandoned: sway can create an output and cannot destroy
                        // one, so an afternoon of launching and killing would climb
                        // to HEADLESS-40.
                        if let Some(host) = self.hosting.host.as_mut() {
                            host.release(gone.place.clone(), gone.size.0, gone.size.1);
                        }
                        self.hosting.attention.remove(&gone.name);
                        drop(gone);
                        if self.hosting.wl_front.as_deref() == Some(name.as_str()) {
                            self.hosting.wl_front = None;
                            self.router.show(&self.screen, self.deck.launched_from);
                            self.window.request_redraw();
                        }
                        self.deck.recents.close(&name);
                        eprintln!("app            {name} killed");
                        return Key::Taken;
                    }
                    // Nothing to stop: a screen leaves the stack and that is the
                    // whole of it.
                    self.deck.recents.close(&name);
                }
                None => {}
            }
            return Key::Taken;
        }

        if self.router.at() == Screen::TextInput {
            if let Some(input) = self.keyboard.input.as_mut() {
                if input.release(event.key) {
                    self.keyboard.dirty = true;
                }
            }
        }
        // The passphrase is shown for as long as OK is down and no longer:
        // it is on screen in plain text, and a key that had to be pressed
        // twice to hide it again would be a way to leave it there.
        if self.router.at() == Screen::Wifi && event.key == FlipperKey::Ok {
            if let wifi::Modal::Details(d) = &mut self.wifi_page.modal {
                if d.reveal {
                    d.reveal = false;
                    self.wifi_page.dirty = true;
                }
            }
        }
        Key::Taken
    }

    /// Tab, with the deck closed: open it over whatever is in front. With nothing
    /// running there is nothing to switch between, so it does nothing.
    pub(crate) fn app_switch_key(&mut self) -> Key {
        // Say why nothing happened: an empty stack is a state the user cannot
        // see, and a key that silently does nothing is the hardest kind of
        // thing to report.
        if self.deck.recents.is_empty() {
            eprintln!("switcher       nothing running to switch to");
            return Key::Passed;
        }
        // A question stays asked. Switching away hides it, dismissing the
        // switcher brings it back, and it is still waiting for the same
        // answer: an install that needed approving is not something to lose
        // because the user looked at something else first.
        let inside_app = matches!(self.router.at(), Screen::AppLog);
        // What the user is looking at is the top card when it is a focused
        // app or one of our tracked screens, and either way that is what
        // the panel is showing right now.
        let front =
            front_card(self.pending_front(), open_screen(self.router.at(), &self.nav.stack));
        // Something of ours in front means the focus starts one below it,
        // which is what makes Tab twice a switch to the previous app. An
        // app waiting on a question counts: it is what the user is looking
        // at.
        let on_top = front.is_some() || inside_app;
        // And it is the most recent thing by definition. Without this the
        // stack keeps whatever order it had, so a card that was in front
        // without being launched sat in the second slot: the very slot the
        // focus starts on, which made every switch land back on it.
        if let Some(name) = front.as_deref() {
            let kind = self.deck.recents.kind(name).unwrap_or(flipper_ui::switcher::Kind::App);
            self.deck.recents.open(name, kind);
        }
        stash_front(&mut self.deck.recents, front, &self.frame);
        // Where dismissing the deck lands: the last screen of ours the user
        // was on, which is never an app and never the deck itself. Recording
        // the screen as it stands sent Back into the app the deck had been
        // opened over, which is the one thing Back from the deck must not do:
        // it is the way out, and the app stays running either way.
        self.deck.before_switcher = match self.router.at() {
            Screen::AppLog | Screen::Switcher => self.deck.launched_from,
            other => other,
        };
        eprintln!("switcher       opened over {:?}", self.deck.before_switcher);
        self.deck.swallow_release = Some(FlipperKey::AppSwitch);
        self.deck.switcher = Some(flipper_ui::switcher::Switcher::open(&self.deck.recents, on_top));
        self.deck.dirty = true;
        self.press.cancel();
        self.router.show(&self.screen, Screen::Switcher);
        Key::Taken
    }

    /// The cards the open deck is showing, photographed again.
    #[cfg(feature = "wayland")]
    pub(crate) fn cards_tick(&mut self) {
        if self.deck.switcher.is_some()
            && self.hosting.carded.elapsed() >= self.hosting.card_watched
        {
            self.hosting.carded = Instant::now();
            let shown: Vec<String> = self
                .deck
                .switcher
                .as_ref()
                .map(|sw| sw.shown().into_iter().map(str::to_string).collect())
                .unwrap_or_default();
            for name in shown {
                if let Some(app) = self.hosting.wl_apps.iter_mut().find(|a| a.name == name) {
                    let took = Instant::now();
                    // Whatever the reader has fetched since last time, then ask for the
                    // next. The frame is already panel-sized and grey, so a card is the
                    // frame itself: no fit, no copy, no wait.
                    if let Some(bytes) = app.session.fresh() {
                        self.deck.recents.snapshot(&name, bytes);
                        self.deck.dirty = true;
                        self.hosting.card_count += 1;
                        self.hosting.card_time += took.elapsed();
                    }
                    app.session.snap();
                }
            }
            // A deck that is already open holds its own copy of the cards, so the new
            // pictures have to be handed to it: updating Recents alone left the deck
            // showing whatever each app looked like when it was opened.
            if let Some(sw) = self.deck.switcher.as_mut() {
                if sw.refresh_from(&self.deck.recents) {
                    self.deck.dirty = true;
                }
            }
        }
    }

    /// What the cards cost, logged once a second.
    #[cfg(feature = "wayland")]
    pub(crate) fn card_cost_tick(&mut self) {
        if self.hosting.card_count > 0
            && self.hosting.card_reported.elapsed() >= Duration::from_secs(1)
        {
            let secs = self.hosting.card_reported.elapsed().as_secs_f32();
            if self.hosting.perflog {
                eprintln!(
                    "cards          {} in {:.1}s, {:.1} ms each, {:.0}% of a core",
                    self.hosting.card_count,
                    secs,
                    self.hosting.card_time.as_secs_f32() * 1000.0 / self.hosting.card_count as f32,
                    self.hosting.card_time.as_secs_f32() * 100.0 / secs,
                );
            }
            self.hosting.card_count = 0;
            self.hosting.card_time = Duration::ZERO;
            self.hosting.card_reported = Instant::now();
        }
    }

    /// The front screen's card, kept at most a second stale.
    pub(crate) fn stash_tick(&mut self) {
        if self.deck.switcher.is_none() && self.deck.card_stash.elapsed() >= Duration::from_secs(1)
        {
            self.deck.card_stash = Instant::now();
            let front =
                front_card(self.pending_front(), open_screen(self.router.at(), &self.nav.stack));
            stash_front(&mut self.deck.recents, front, &self.frame);
        }
    }

    /// The switcher, while it is open: what its animation decided, and its cards.
    pub(crate) fn switcher_tick(&mut self) -> Turn {
        if let Some(sw) = self.deck.switcher.as_mut() {
            match sw.tick() {
                Some(flipper_ui::switcher::Action::Launch(name, kind)) => {
                    self.deck.switcher = None;
                    // A hosted app has been drawing all along on its own output, so
                    // bringing it back is naming it: the next turn of the loop reads
                    // its frame and puts it on the panel.
                    #[cfg(feature = "wayland")]
                    if self.hosting.wl_apps.iter().any(|a| a.name == name) {
                        self.hosting.wl_front = Some(name.clone());
                        self.hosting.wl_since = Instant::now();
                        self.hosting.wl_drawn = false;
                        self.hosting.wl_fresh = true;
                        // Our own UI goes back to the screen behind the deck. Left on
                        // the deck it would draw a switcher that is no longer open.
                        self.router.show(&self.screen, self.deck.before_switcher);
                        // Back from here goes where the deck was opened over, not
                        // where the app happened to be started an hour ago.
                        self.deck.launched_from = self.deck.before_switcher;
                        self.deck.recents.open(&name, kind);
                        eprintln!(
                            "app            front is {name} (card, back goes to {:?})",
                            self.deck.launched_from
                        );
                        return Turn::Next;
                    }
                    if self.deps_view.stage.is_some() && self.pending_app() == Some(name.as_str()) {
                        self.deps_view.detached = false;
                        eprintln!("app            back to the install log (card, tick)");
                        return Turn::Next;
                    }
                    if let Some(to) = launch_card(
                        &self.screen,
                        &mut self.deck.recents,
                        &mut self.nav.stack,
                        &name,
                        kind,
                        &self.net_now,
                    ) {
                        self.router.show(&self.screen, to);
                    }
                    self.mgr.dirty |= name == MANAGER_TITLE;
                }
                Some(flipper_ui::switcher::Action::Close) => {
                    eprintln!(
                        "switcher       closing back to {:?} (tick)",
                        self.deck.before_switcher
                    );
                    self.deck.switcher = None;
                    self.router.show(
                        &self.screen,
                        if (self.deps_view.stage.is_some() && !self.deps_view.detached)
                            || self.modal.dialog.is_some()
                        {
                            Screen::Apps
                        } else {
                            self.deck.before_switcher
                        },
                    );
                }
                Some(flipper_ui::switcher::Action::Kill(name, _)) => {
                    // Dropping the session signals the app's process group, so a game
                    // and the self that launched it go together. The host compositor
                    // stays up, and its output is released just below.
                    #[cfg(feature = "wayland")]
                    if let Some(at) = self.hosting.wl_apps.iter().position(|a| a.name == name) {
                        let gone = self.hosting.wl_apps.remove(at);
                        if let Some(host) = self.hosting.host.as_mut() {
                            host.release(gone.place.clone(), gone.size.0, gone.size.1);
                        }
                        self.hosting.attention.remove(&gone.name);
                        drop(gone);
                        if self.hosting.wl_front.as_deref() == Some(name.as_str()) {
                            self.hosting.wl_front = None;
                            self.router.show(&self.screen, self.deck.launched_from);
                            self.window.request_redraw();
                        }
                        self.deck.recents.close(&name);
                        eprintln!("app            {name} killed");
                        return Turn::Next;
                    }
                    self.deck.recents.close(&name);
                }
                None => {}
            }
        }
        if let Some(sw) = self.deck.switcher.as_ref().filter(|sw| sw.animating() || self.deck.dirty)
        {
            self.deck.dirty = sw.animating();
            let cards: Vec<flipper_ui::ui::SwitchCard> =
                sw.placed().into_iter().map(|p| card_of(&p, &mut self.deck.card_images)).collect();
            self.screen.set_switch_cards(slint::ModelRc::new(slint::VecModel::from(cards)));
            self.screen.set_switch_can_kill(sw.can_kill());
            self.screen.set_switch_pressed_slot(self.press.soft_slot());
            self.screen.set_switch_empty("No running apps".into());
        }
        Turn::Carry
    }
}
