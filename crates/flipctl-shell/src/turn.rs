//! One turn of the render loop: read the keys, run every screen's ticks, act on a
//! press whose flash has been seen, and draw.

use std::time::{Duration, Instant};

use flipper_sys::source::Source;
use flipper_ui::evdev::EvdevSource;
use flipper_ui::slint_render::render_into;
use flipper_ui::theme::timing;
use flipper_ui::ui::Screen;
#[cfg(feature = "remote")]
use flipper_ui::FrameSink;
use flipper_ui::{FlipperKey, Frame, InputSource, PANEL_H, PANEL_W};

use crate::dialog::KbFor;
use crate::panel::{Key, PanelOut, Shell, Turn, HOUSEKEEPING, PACE};
use crate::{detail, menu};

/// How long the loop keeps its pace after a press or news. What a turn raises for a
/// later one, a list to draw again for one, is then acted on at the next.
const STIRRED: Duration = Duration::from_millis(100);

/// How a turn ended.
#[derive(PartialEq, Eq, Debug)]
pub(crate) enum End {
    /// Left early, already paced or with more to do at once.
    Early,
    /// Ran to the end: wait for a key or the next tick.
    Full,
    /// The frames asked for have been drawn.
    Done,
}

/// What the loop carries from one turn to the next, outside any screen.
pub(crate) struct Loop {
    pub(crate) auto: bool,
    pub(crate) bench: bool,
    pub(crate) max_frames: Option<u64>,
    pub(crate) kernels: flipper_sys::boot::Kernels,
    /// Every key, with the state that decides what happens to it: FLIPCTL_KEYLOG=1.
    pub(crate) keylog: bool,
    /// The buttons, which may appear after we start, and when they were last looked for.
    pub(crate) input: Option<EvdevSource>,
    pub(crate) look_for_input: bool,
    pub(crate) looked_for_input: Instant,
    /// The socket a desktop hands a bundle to.
    pub(crate) ipc: Option<flipper_host::ipc::Listener>,
    /// Animated icons advance while a row is selected. Driven here rather than by
    /// Slint's animation-tick so the loop knows a repaint is due.
    pub(crate) tick: i32,
    pub(crate) icon_tick: Instant,
    pub(crate) last_selected: i32,
    /// Set when a key is handled, cleared by the next commit, so the log shows the
    /// real key-to-frame delay rather than a guess.
    pub(crate) key_at: Option<Instant>,
    /// How long the press being handled took to reach us, where the sink can tell.
    pub(crate) key_waited: Option<Duration>,
    /// Commit latency is the number that matters: the SPI transfer alone is
    /// 37152 bytes at 20MHz, about 14.9ms, and the driver re-sends the whole
    /// frame on every atomic update.
    pub(crate) frames: u64,
    pub(crate) render_total: Duration,
    pub(crate) commit_total: Duration,
    pub(crate) commit_worst: Duration,
    pub(crate) started: Instant,
    pub(crate) last_auto: Instant,
    /// When a press or news last ended the wait, or a turn left early.
    pub(crate) stirred: Instant,
    /// The bar polls sysfs on its own cadence and only reports a change, so an
    /// unchanged battery reading never dirties the screen.
    pub(crate) status: flipper_sys::StatusSource,
    /// Merged queue so panel buttons and browser clicks take the same path.
    pub(crate) pending_input: Vec<flipper_ui::KeyEvent>,
    /// The browser view's presses, kept apart only so a console app in front can tell
    /// them from the buttons: those it has to be handed, these the kernel has already
    /// delivered. Everywhere else the two are the same thing and are read together.
    pub(crate) pending_remote: Vec<flipper_ui::KeyEvent>,
    /// Whether an app had the panel on the previous turn, so the turn it stops having
    /// it can be committed in full.
    pub(crate) was_app_panel: bool,
    /// What a press arrives on, gathered each turn for the wait at its end.
    pub(crate) keys: Vec<std::os::fd::RawFd>,
}

impl Loop {
    /// A loop with no buttons, no socket and a status bar that never changes.
    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self {
            auto: false,
            bench: false,
            max_frames: None,
            kernels: flipper_sys::boot::Kernels::default(),
            keylog: false,
            input: None,
            look_for_input: false,
            looked_for_input: Instant::now(),
            ipc: None,
            tick: 0,
            icon_tick: Instant::now(),
            last_selected: -1,
            key_at: None,
            key_waited: None,
            frames: 0,
            render_total: Duration::ZERO,
            commit_total: Duration::ZERO,
            commit_worst: Duration::ZERO,
            started: Instant::now(),
            last_auto: Instant::now(),
            stirred: Instant::now(),
            status: flipper_sys::StatusSource::fixed(flipper_sys::status::Status::default()),
            pending_input: Vec::new(),
            pending_remote: Vec::new(),
            was_app_panel: false,
            keys: Vec::new(),
        }
    }

    pub(crate) fn report(&self) {
        let elapsed = self.started.elapsed();
        eprintln!("frames        {}", self.frames);
        eprintln!("elapsed       {:.2}s", elapsed.as_secs_f32());
        if self.frames > 0 {
            let frames = self.frames as f32;
            eprintln!("render mean   {:.2}ms", self.render_total.as_secs_f32() * 1000.0 / frames);
            eprintln!("commit mean   {:.2}ms", self.commit_total.as_secs_f32() * 1000.0 / frames);
            eprintln!("commit worst  {:.2}ms", self.commit_worst.as_secs_f32() * 1000.0);
            eprintln!("throughput    {:.1} fps sustained", frames / elapsed.as_secs_f32());
        }
    }
}

impl Shell {
    /// What the system tells the loop about, for the wait at the end of a turn: the
    /// radios and the USB-C port always, the routing table while its page is open.
    fn sources(&self) -> Vec<&dyn Source> {
        let mut all: Vec<&dyn Source> = vec![&self.net, &self.usb.watch];
        if let Some(routes) = self.detail_feeds.source() {
            all.push(routes);
        }
        all
    }

    /// How long the loop may sleep after a full turn, if no press and no news ends it.
    ///
    /// The pace, unless the home screen or a list is up with nothing under way: those
    /// move only by the clocks asked here, and what else changes them can wait for the
    /// housekeeping. A screen missing here costs CPU, never a late picture.
    pub(crate) fn rest(&self, lp: &Loop) -> Duration {
        let busy = lp.auto
            || lp.stirred.elapsed() < STIRRED
            || self.press.showing()
            || self.nav.arrow.is_some()
            || self.modal.dialog.is_some()
            || self.usb.question.is_some()
            || self.usb.settle.is_some()
            || self.usb.applying.is_some()
            || self.installing.is_some()
            || self.catalogue.is_some();
        #[cfg(feature = "wayland")]
        let busy = busy
            || self.hosting.wl_front.is_some()
            || self.hosting.wl_apps.iter().any(|app| !app.placed);
        if busy {
            return PACE;
        }
        let next = match self.router.at() {
            Screen::Idle => self.home.still_for(lp.started),
            Screen::Menu | Screen::Apps | Screen::Manager | Screen::ManagerInfo => {
                Duration::from_millis(timing::ICON_FRAME_MS as u64)
                    .saturating_sub(lp.icon_tick.elapsed())
            }
            _ => PACE,
        };
        next.min(HOUSEKEEPING)
    }

    pub(crate) fn turn(&mut self, lp: &mut Loop) -> std::io::Result<End> {
        // The app in front asked for the background: for Back on its first step, or,
        // when true, for an Esc it left, which lands on the home screen.
        // A desktop handing a bundle over: list it, start it or front it, and answer.
        // The reply says what was accepted, not what came of it: the outcome shows on
        // the panel as it does for a launch from the list.
        #[cfg(feature = "wayland")]
        let asked_leave = self.ipc_tick(&mut lp.ipc);
        #[cfg(not(feature = "wayland"))]
        self.ipc_tick(&mut lp.ipc);

        // A recording ends when its app hangs up or quits. Its app coming back to the
        // front holds it, before that app's first frame is committed, so the recorder
        // never films itself.
        #[cfg(feature = "wayland")]
        self.rec_tick();

        // An app's keyboard outlives nothing: the app that asked has gone, or is no
        // longer the one in front, so nobody is waiting for the text.
        #[cfg(feature = "wayland")]
        if matches!(&self.keyboard.purpose, KbFor::App { name, .. } if self.hosting.wl_front.as_deref() != Some(name.as_str()))
        {
            self.app_kb_done(None);
        }

        #[cfg(feature = "remote")]
        if let Some(view) = self.web.view.as_mut() {
            view.woken();
            // A browser opening mid-idle needs the screen as it stands; nothing
            // has changed, so nothing would otherwise be sent.
            if view.take_new_viewer() {
                // Whichever of the two is actually on the glass. Under an app that
                // is the app's last frame; our own buffer holds the screen it
                // covered, and sending that is how a viewer ended up watching a
                // spinner over an app that had already started.
                let showing: &[flipper_ui::pixel::Gray8] = if self.web.app_frame_seen.is_empty() {
                    &self.frame
                } else {
                    &self.web.app_frame_seen
                };
                if !showing.is_empty() {
                    eprintln!(
                        "remote viewer  connected, sending the current {} frame",
                        if self.web.app_frame_seen.is_empty() { "panel" } else { "app" }
                    );
                    view.commit(
                        Frame::new(showing, PANEL_W, PANEL_H),
                        flipper_ui::Rect::new(0, 0, PANEL_W, PANEL_H),
                    )?;
                }
            }
            while let Some(event) = view.poll() {
                // Kept apart from the buttons until the console block has had them:
                // a simulated press has reached nothing yet, where a real one has
                // already been delivered to the VT by the kernel.
                lp.pending_remote.push(event);
            }
        }
        if let Some(sink) = self.sink.as_mut() {
            while let Some(event) = sink.poll_key() {
                lp.pending_input.push(event);
            }
        }
        // Not every turn: opening them walks /dev/input.
        if lp.look_for_input
            && lp.input.is_none()
            && lp.looked_for_input.elapsed() >= Duration::from_secs(1)
        {
            lp.looked_for_input = Instant::now();
            if let Ok(source) = EvdevSource::open() {
                eprintln!("buttons        appeared");
                lp.input = Some(source);
            }
        }
        if let Some(input) = lp.input.as_mut() {
            while let Some(event) = input.poll() {
                lp.pending_input.push(event);
            }
        }
        // How long the newest press took to reach us, from whichever stamped it.
        let age = lp
            .input
            .as_mut()
            .and_then(EvdevSource::key_age)
            .or_else(|| self.sink.as_mut().and_then(PanelOut::key_age));
        if age.is_some() {
            lp.key_waited = age;
        }
        // What a press arrives on, whichever this build reads: the buttons and the pad
        // on their own, or the compositor's connection. The turn's wait ends on any.
        lp.keys = lp
            .input
            .iter()
            .flat_map(EvdevSource::fds)
            .map(|fd| std::os::fd::AsRawFd::as_raw_fd(&fd))
            .collect();
        lp.keys.extend(self.pad.as_ref().map(|p| std::os::fd::AsRawFd::as_raw_fd(&p.fd())));
        lp.keys.extend(self.sink.as_ref().and_then(PanelOut::key_fd));
        // What the browser view and the socket ask for, looked at above.
        #[cfg(feature = "remote")]
        lp.keys.extend(self.web.view.as_ref().and_then(|view| view.fd()));
        lp.keys.extend(lp.ipc.as_ref().and_then(|ipc| ipc.fd()));
        // And what the system tells us about, so news ends the wait as a press does.
        // Woken here, at the top of the turn: news that comes in during it still ends
        // this turn's wait, and news left for a later turn does not end every one.
        for source in self.sources() {
            source.woken();
            lp.keys.extend(source.fd());
        }

        // An app that has just started has no window yet, so the compositor cannot be
        // told which one is the app's until it draws. Asked every turn until it takes,
        // which is a single IPC call and stops as soon as it lands.
        #[cfg(feature = "wayland")]
        self.place_tick();

        // An app that has ended, whether it was asked to or crashed on its own: its
        // card goes, its output goes back, and the panel returns to whatever the app
        // was opened from. A card that leads to a dead process is worse than no card.
        #[cfg(feature = "wayland")]
        self.reap_tick();

        // The keyboard goes to the workspace that is focused, and placing a window
        // does not focus it: an app moved onto its own output stayed unfocused, so
        // every key went to whichever app had the focus before. Checked here rather
        // than at each launch, because a card coming forward and a window being placed
        // are two ways into the same state, and one IPC call per change is the cost.
        #[cfg(feature = "wayland")]
        self.focus_tick();

        // How fast each app's output runs, by what is looking at it: the panel, the
        // deck, or nothing. One IPC call per change, and none when nothing changed.
        #[cfg(feature = "wayland")]
        self.attention_tick();

        // A launch on the last turn means everything still queued predates the app that
        // now has the panel: dropped rather than delivered, because Back and AppSwitch
        // put the front app away and would have retired this one before it ever drew.
        // Emptied here, above the block that consumes the queue: below it, which is
        // where this started, the keys had already been delivered.
        if self.drop_pending {
            self.drop_pending = false;
            lp.pending_input.clear();
            lp.pending_remote.clear();
        }

        // The battery, the radios and the modem. Above the front-app block, because
        // an app that borrows the status bar wears what this reads: polled below it,
        // the borrowed bar was lifted once at launch and then said the same thing for
        // as long as the app was in front.
        self.status_tick(&mut lp.status);

        // The Desktop card follows the HDMI cable. Started while the card is up, kept
        // under the deck, dropped anywhere else.
        self.hdmi_tick();

        // The browser view's retry is machine work too: a port busy at startup frees
        // up on its own, and waiting for the panel to come back before noticing meant
        // a long app session ran deaf to the end of it.
        // A port that was taken at startup will not stay taken: the usual cause is
        // an older instance still shutting down, and the endpoint carries the two
        // keys the compositor reserves for us, so keep trying rather than running on
        // half deaf.
        #[cfg(feature = "remote")]
        self.rebind_tick();

        // Housekeeping that belongs to the machine rather than to the screen, and so
        // runs whoever owns the panel. It sits above the front-app section because that
        // section ends in a `continue` once an app is drawing: anything below it is
        // skipped for as long as an app is in front.
        // Every app is a client of one compositor, so a compositor fault is not one
        // app's problem but all of them at once. Said plainly rather than left as a
        // panel of dead cards, and the next launch starts a new one.
        #[cfg(feature = "wayland")]
        self.host_tick();

        // The USB-C port, whoever owns the panel: a phone plugged in is news over
        // an app as much as over the menu.
        self.usb_tick();

        // The browser page can install and remove too, and it is a different thread
        // with no idea what is on the panel. It is told what is running, so it
        // refuses to delete one of those, and it says when it has changed the
        // folder, so the list here is looked at again rather than going stale.
        #[cfg(feature = "remote")]
        self.page_tick();

        // The catalogue, whenever the thread that asked for it has an answer. Here
        // rather than in the key handler because it arrives on its own schedule and
        // the tab is showing a notice until it does.
        self.shop_tick();

        // An install under way. The dialog it was confirmed in is also where it
        // reports, so the question turns into progress in place.
        self.install_tick();

        // The Apps list, drawn again once it is the screen: after a rediscovery, or
        // the first time it is shown at all. Flag-driven rather than every pass,
        // because handing Slint a fresh model is a change even when the rows are
        // identical, and doing that on a still screen repaints the panel forever.
        self.app_list_tick();

        // The manager's list, drawn again when it comes back from behind an app it
        // started: the body it draws into is the Apps screen's too.
        self.manager_tick();

        // Everything above can have put something else on the panel, and the keys
        // below go to the deck whenever it is open.
        self.drop_hidden_deck();

        // The host compositor runs with no input devices at all: flipctl holds the
        // buttons, so every press is forwarded, physical and simulated alike, but for
        // AppSwitch, and Back to an app that does not take it. Those two are what
        // sends an app to the background, and an app that takes Back asks for that
        // itself when it has no step left to go back.
        // Not while the USB-C question is up: it has the panel and the keys.
        #[cfg(feature = "wayland")]
        if self.front_app_tick(
            &mut lp.pending_input,
            &mut lp.pending_remote,
            lp.keylog,
            asked_leave,
            lp.bench,
            &lp.keys,
        ) == Turn::Next
        {
            return Ok(End::Early);
        }

        // Nothing of ours can tell a simulated press from a real one, and nothing of
        // ours should: only the console block cares, because only it has to decide
        // whether the kernel has already delivered the key.
        lp.pending_input.append(&mut lp.pending_remote);

        for event in lp.pending_input.drain(..) {
            // Every key, with the state that decides what happens to it. Behind an
            // environment variable because it is one line per press and the useful
            // question is always "did this reach us at all, and what were we
            // showing": FLIPCTL_KEYLOG=1.
            if lp.keylog {
                eprintln!(
                    "key            {:?} down={} screen={:?} switcher={} front={:?}",
                    event.key,
                    event.down,
                    self.router.at(),
                    self.deck.switcher.is_some(),
                    {
                        #[cfg(feature = "wayland")]
                        {
                            self.hosting.wl_front.as_deref()
                        }
                        #[cfg(not(feature = "wayland"))]
                        {
                            Option::<&str>::None
                        }
                    }
                );
            }
            if self.usb.question.is_some() && self.usb_key(event) == Key::Taken {
                continue;
            }

            #[cfg(feature = "wayland")]
            if matches!(self.keyboard.purpose, KbFor::App { .. })
                && self.app_keyboard_key(event) == Key::Taken
            {
                continue;
            }

            if !event.down && self.release_key(event) == Key::Taken {
                continue;
            }
            // With the deck open, nothing underneath sees a press.
            //
            // The switcher acts on releases, so a press went straight past it to
            // whatever it was drawn over: Back closed the deck on its release and
            // popped a menu level on its press, landing a level above where the
            // user had been. Everything the deck does with a key it does on the way
            // up, so a press has nowhere else to go.
            if self.deck.switcher.is_some() {
                continue;
            }

            lp.key_at = Some(Instant::now());
            // Report which on-screen slot a soft key sits under, so the log
            // proves the labels line up with the hardware instead of us
            // assuming it.
            let slot = FlipperKey::SOFT_ROW.iter().position(|k| *k == event.key);
            let menu_labels = menu::menu_labels(self.menu.row(&self.machine));
            match slot {
                Some(i) if menu_labels[i].is_empty() => {
                    eprintln!("key {} -> slot {i}, no label", event.key.name())
                }
                Some(i) => {
                    eprintln!("key {} -> slot {i} \"{}\"", event.key.name(), menu_labels[i])
                }
                None => eprintln!("key {}", event.key.name()),
            }
            eprintln!(
                "  handled on   screen={:?} switcher={} stack={}",
                self.router.at(),
                if self.deck.switcher.is_some() { "open" } else { "closed" },
                self.menu.stack.len()
            );

            // A labelled soft key must do something, or the label is a lie.
            let on_menu_now = self.router.at() == Screen::Menu;
            let labels: &[&str; 5] = if on_menu_now { &menu_labels } else { &menu::IDLE_LABELS };
            let labelled_soft = slot.is_some_and(|i| !labels[i].is_empty());

            // Tab belongs to the system, not to whatever is in front. It is
            // handled before the focused app is offered the key, which is what
            // lets a second app be brought forward at all.
            if event.key == FlipperKey::AppSwitch
                && self.deck.switcher.is_none()
                && self.app_switch_key() == Key::Taken
            {
                continue;
            }

            // Esc goes home from any of our screens, at any depth, where Back goes one
            // step. It drops at once what Back would drop on the way out of each. A
            // dialog answers Esc with its own button, and nothing still running is
            // left: a profile update, a boot menu action or a boot under way. Acted on
            // at once: the slot carries no label, so there is no press to show first.
            if event.key == FlipperKey::Escape
                && self.modal.dialog.is_none()
                && matches!(
                    self.router.at(),
                    Screen::Menu
                        | Screen::Detail
                        | Screen::Ethernet
                        | Screen::Wifi
                        | Screen::Modem
                        | Screen::Boot
                        | Screen::Apps
                        | Screen::Manager
                        | Screen::ManagerInfo
                )
                && !matches!(&self.detail_page.live, Some(detail::Live::Profile(p)) if p.busy())
                && (self.router.at() != Screen::Boot
                    || self.boot_screen.menu.as_ref().is_some_and(|m| m.can_leave()))
            {
                self.go_home();
                eprintln!("screen         idle (esc)");
                continue;
            }

            if self.modal.dialog.is_some() && self.dialog_key(event) == Key::Taken {
                continue;
            }

            if self.ethernet_key(event) == Key::Taken {
                continue;
            }

            if self.router.at() == Screen::Wifi && self.wifi_key(event) == Key::Taken {
                continue;
            }

            if self.router.at() == Screen::Idle && self.idle_key(event, lp.started) == Key::Taken {
                continue;
            }

            if self.detail_key(event) == Key::Taken {
                continue;
            }

            let took = match self.router.at() {
                Screen::Manager => self.manager_key(event),
                Screen::ManagerInfo => self.manager_info_key(event),
                Screen::Apps => self.app_list_key(event),
                Screen::TextInput => self.text_input_key(event),
                Screen::Boot => self.boot_key(event),
                _ => Key::Passed,
            };
            if took == Key::Taken {
                continue;
            }

            self.menu_key(event, on_menu_now, slot, labelled_soft);
        }

        if let Some((pressed_key, pressed_slot)) = self.press.expired(Instant::now()) {
            let slot = pressed_slot;
            // The flash has been seen; now do what the button says.
            {
                let key = pressed_key;
                // A dialog's own buttons, resolved before anything else since it
                // was holding every key. Only while it is actually on screen: with
                // an app or the switcher in front it is covered, not asked, and a
                // soft key pressed over there is not an answer to it.
                let covered = self.deck.switcher.is_some();
                if let Some((choice, port)) = self.usb.question.take() {
                    self.usb_act(slot, choice, port);
                } else if let Some(d) = self.modal.dialog.take().filter(|_| !covered) {
                    self.dialog_act(slot, d);
                } else if self.router.at() == Screen::Wifi {
                    self.wifi_act();
                } else if self.router.at() == Screen::Modem {
                    self.modem_act(key);
                } else if matches!(self.router.at(), Screen::Detail | Screen::Ethernet) {
                    self.detail_act(key);
                } else if key == FlipperKey::Ok && self.router.at() == Screen::Apps {
                    if self.apps_act() == Turn::Next {
                        return Ok(End::Early);
                    }
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && self.router.at() == Screen::Manager
                    && self.mgr.install
                {
                    self.shop_act();
                } else if (key == FlipperKey::Ok || key == FlipperKey::Run)
                    && self.router.at() == Screen::Manager
                {
                    self.manager_act();
                } else if self.router.at() == Screen::ManagerInfo {
                    self.manager_info_act(key);
                } else if key == FlipperKey::Ok && self.router.at() == Screen::Idle {
                    self.router.show(&self.screen, Screen::Menu);
                    eprintln!("screen         menu");
                } else if key == FlipperKey::Run
                    && slot == Some(4)
                    && self.router.at() == Screen::Menu
                {
                    self.preview_act();
                } else if key == FlipperKey::Ok
                    && self.router.at() == Screen::Menu
                    && self.menu_act(lp.kernels) == Turn::Next
                {
                    return Ok(End::Early);
                }
            }
        }

        // The chevron flash is its own timer: it is shorter-lived than a scene
        // change and must not be tangled up with the press flash.
        if self.nav.arrow.is_some_and(|(_, until)| Instant::now() >= until) {
            self.nav.arrow = None;
        }

        // Nothing is on the panel for us, so nobody reads frames: a backgrounded app
        // keeps drawing for its own sake and we stop looking.
        #[cfg(feature = "wayland")]
        if self.hosting.wl_front.is_none() {
            for app in self.hosting.wl_apps.iter_mut() {
                app.session.stream(false);
            }
        }

        // Only while the deck is open, and every card it is showing: the neighbours
        // are on screen as strips beside the focused one, and a strip of a picture
        // that stopped moving is exactly what a dead tile looks like. An app with no
        // card in the deck is not photographed into a drawer.
        #[cfg(feature = "wayland")]
        self.cards_tick();

        // What the cards cost, as a share of one core, so the refresh rate is chosen
        // on a number rather than on a feeling.
        #[cfg(feature = "wayland")]
        self.card_cost_tick();

        // A second's worth of staleness at most, and only a 36KB copy when there is
        // something in front worth photographing.
        self.stash_tick();

        // The switcher, while it is open. Its cards are rebuilt on every frame of
        // an animation, which is what an animation is; at rest nothing changes and
        // the loop settles.
        if self.switcher_tick() == Turn::Next {
            return Ok(End::Early);
        }

        // The pad, which only the text-input screen has anything to do with. Read
        // even when another screen is up so a stroke that started elsewhere does
        // not arrive as one enormous jump the moment the keyboard opens.
        self.pad_tick();

        // The text-input screen. Its cells are rebuilt only when something moved:
        // the number row's wave, a press flash and the caret's blink are the only
        // things that change on their own, and each says so.
        self.text_input_tick();

        // The boot menu, while it is the screen showing: everything that lands on
        // its own -- the profile read, the popup's two reads, an action finishing,
        // the countdown running out, the boot answering -- and then the view it
        // produces, mapped onto this program's own components.
        self.boot_tick();

        // An open detail screen repaints when its poller has something new, and
        // on the frame after a key moved its scroll.
        self.detail_tick();

        // A screen's pollers belong to the screen, so they are dropped here rather
        // than at each way out of it. Every exit was supposed to do it itself and
        // only the Escape key ever did: leaving the 5G Modem page through the deck
        // left four subprocesses every two seconds running against a screen nobody
        // was looking at, for as long as the session lasted.
        //
        // The deck counts as still being on the screen underneath it. It is an
        // overlay the user comes back from, and dropping the watch there would put
        // them back on a page frozen at whatever it last read.
        //
        // One case this does not catch: an app in front leaves the screen enum
        // alone, by design -- an app draws its own screen and there is none of ours
        // for it to be. A page whose app was launched over it keeps polling.
        if self.detail_page.live.is_some()
            && !matches!(
                self.router.at(),
                Screen::Detail | Screen::Ethernet | Screen::Modem | Screen::Switcher
            )
        {
            self.detail_page.close();
        }
        self.detail_feeds.follow(&self.detail_page);
        // Stepped out of rather than backed out of: the deck, an app launched over
        // it, anything that changes the screen without the menu's own Back. Same
        // principle as a screen's pollers, and the same two exceptions -- the deck
        // is an overlay the user returns from, and a rename is this menu's own
        // keyboard with its list still behind it.
        if self.boot_screen.menu.is_some()
            && !matches!(self.router.at(), Screen::Boot | Screen::Switcher)
            && !(self.router.at() == Screen::TextInput
                && matches!(self.keyboard.purpose, KbFor::Boot))
        {
            self.close_boot();
        }
        if self.wifi_page.is_open()
            && !matches!(self.router.at(), Screen::Wifi | Screen::Switcher)
            // The passphrase keyboard is this page's own: the scan list is still
            // open behind it and the join it is collecting for needs the watcher.
            && !(self.router.at() == Screen::TextInput
                && matches!(self.keyboard.purpose, KbFor::Wifi))
        {
            self.wifi_page.close();
        }
        // Its reads are the page's, gone with it however it was left.
        if !self.wifi_page.is_open() {
            self.wifi_feeds = None;
        }

        // A modem came, went, or its entry says something new.
        self.modem_rows_tick();

        // Radio state moved, so any row whose status reads it has to be rebuilt.
        self.net_tick();

        // The Wi-Fi page: what landed on its own since the last frame, and then the
        // frame itself.
        self.wifi_tick(lp.started);

        // Nothing repaints unless something changed, so an unattended run needs
        // a reason to redraw. Reuse the animated-icon cadence.
        let auto_period = if lp.bench {
            Duration::ZERO
        } else {
            Duration::from_millis(timing::ICON_FRAME_MS as u64)
        };
        if lp.auto && lp.last_auto.elapsed() >= auto_period {
            self.menu.step(&self.machine);
            lp.last_auto = Instant::now();
        }

        self.home_tick();

        // Keep the selection inside the viewport. Navigation wraps, so jumping
        // from the last row to the first has to scroll all the way back.
        self.menu_view_tick();

        // A dialog's press flash belongs to its own button, so the row underneath
        // must not fill at the same time.
        self.screen.set_pressed(self.press.row_pressed());
        self.screen.set_arrow_pressed(self.nav.arrow.map_or(0, |(dir, _)| dir));
        // A notice whose time is up closes, though not while one of its buttons is
        // flashing: that press would then land on the screen underneath once the
        // dialog had gone.
        self.dialog_view_tick();

        self.screen.set_detail_pressed_slot(if self.router.at() == Screen::Detail {
            self.press.soft_slot()
        } else {
            -1
        });
        self.screen
            .set_detail_row_pressed(self.router.at() == Screen::Detail && self.press.row_pressed());
        let on_modem = self.router.at() == Screen::Modem;
        self.screen.set_modem_pressed_slot(if on_modem { self.press.soft_slot() } else { -1 });
        self.screen.set_modem_pressed(on_modem && self.press.row_pressed());
        self.screen.set_idle_pressed_slot(self.press.soft_slot());
        self.screen.set_menu_pressed_slot(self.press.soft_slot());
        self.screen.set_app_pressed_slot(self.press.soft_slot());
        self.screen.set_kb_pressed_slot(self.press.soft_slot());
        // The strip's phase restarts whenever the selection moves. MenuLine.js
        // measures elapsed time from `_selectedAt`, not from a global clock, so the
        // first frame drawn after a row lights up is frame 1. Without the reset a
        // newly selected row can land on frame 0, which is what the unselected row
        // was already showing, and the motion is missed entirely.
        if self.menu.selected != lp.last_selected {
            lp.last_selected = self.menu.selected;
            lp.tick = 0;
            lp.icon_tick = Instant::now();
            self.screen.set_tick(lp.tick);
        } else if lp.icon_tick.elapsed() >= Duration::from_millis(timing::ICON_FRAME_MS as u64) {
            lp.icon_tick = Instant::now();
            lp.tick += 1;
            self.screen.set_tick(lp.tick);
        }
        // Basic's dolphin: now and then a bubble, typed out while the mouth moves.
        // Leaving the home screen ends whatever the dolphin was saying, greeting included.
        self.mascot_tick(lp.started);

        slint::platform::update_timers_and_animations();

        // An app that has been started and has not drawn yet. Starting one costs about
        // a second for an interpreter with a runtime to mount and a drawing stack to
        // import, and the panel would otherwise sit on the screen it was opened from
        // with nothing to say it is working.
        #[cfg(feature = "wayland")]
        {
            let starting = self.hosting.wl_front.is_some() && !self.hosting.wl_drawn;
            if starting {
                // Phase from the launch, not from the process, so the first turn of
                // the spinner is the moment the app was asked for.
                let step = self.hosting.wl_since.elapsed().as_millis()
                    / timing::SPIN_FRAME_MS.max(1) as u128;
                let frame = (step % flipper_ui::theme::metric::SPIN_FRAMES.max(1) as u128) as i32;
                if frame != self.hosting.app_spin {
                    self.hosting.app_spin = frame;
                    self.screen.set_app_spin(frame);
                    self.window.request_redraw();
                }
            }
            if starting != self.hosting.app_starting {
                self.hosting.app_starting = starting;
                self.screen.set_app_starting(starting);
                self.window.request_redraw();
            }
        }

        // Whose picture the panel is showing. An app that has drawn owns it, and our
        // own UI must not commit over it: the status line ticks once a second, which
        // is damage, which would put the Apps list on top of a running game for a
        // frame every second.
        #[cfg(feature = "wayland")]
        let app_owns_panel = self.hosting.wl_front.is_some()
            && self.hosting.wl_drawn
            && self.usb.question.is_none()
            && !matches!(self.keyboard.purpose, KbFor::App { .. });
        #[cfg(not(feature = "wayland"))]
        let app_owns_panel = false;

        // Taking the panel back from an app needs the whole panel, not the damage.
        // An app's frame covers all of it, and ours are committed damage-only, so the
        // first frame back would repaint a clock over a game's last picture and leave
        // the rest of it there: the panel reads as blank while the browser view, which
        // takes whole frames, looks perfectly healthy.
        let taking_back = lp.was_app_panel && !app_owns_panel;
        lp.was_app_panel = app_owns_panel;
        // Ours again, so the app's last frame is no longer what anybody is looking
        // at and a viewer arriving now wants our own buffer.
        #[cfg(feature = "remote")]
        if !app_owns_panel {
            self.web.app_frame_seen.clear();
        }
        if taking_back {
            self.window.request_redraw();
        }

        // Latency instrumentation: how long from a key being handled to the frame
        // that reflects it being handed to the sinks.
        let render_start = Instant::now();
        // Not drawn at all while an app owns the panel. Rendering our own scene took
        // about 9ms of every frame and went nowhere: the panel had the app's picture
        // and the browser view had the same. Slint paints the whole buffer whenever it
        // does render, and taking the panel back forces one, so nothing is lost.
        let damage = if app_owns_panel { None } else { render_into(&self.window, &mut self.frame) };
        let render = render_start.elapsed();
        lp.render_total += render;
        // Slint is told to treat every render as a new buffer, so `frame` is complete
        // whatever the damage says, and claiming all of it is honest.
        let damage = match (damage, taking_back) {
            (_, true) => Some(flipper_ui::Rect::new(0, 0, PANEL_W, PANEL_H)),
            (other, false) => other,
        };

        if let Some(damage) = damage {
            let commit_start = Instant::now();
            let composed = Frame::new(&self.frame, PANEL_W, PANEL_H);
            if let Some(sink) = self.sink.as_mut() {
                if !app_owns_panel {
                    sink.commit(composed, damage)?;
                }
            }
            #[cfg(feature = "wayland")]
            if let Some(tap) = self.hosting.rec_tap.as_mut().filter(|_| !app_owns_panel) {
                tap.frame(self.hosting.wl_front.as_deref(), &self.frame, PANEL_W, PANEL_H);
            }
            #[cfg(feature = "remote")]
            if let Some(view) = self.web.view.as_mut() {
                if !app_owns_panel {
                    view.commit(composed, damage)?;
                }
            }
            if !app_owns_panel {
                self.press.seen();
            }
            let took = commit_start.elapsed();
            lp.commit_total += took;
            lp.commit_worst = lp.commit_worst.max(took);
            lp.frames += 1;

            if lp.frames == 1 {
                eprintln!(
                    "first frame committed: {}x{} panel, damage {}x{} at ({}, {})",
                    PANEL_W, PANEL_H, damage.w, damage.h, damage.x, damage.y
                );
                // And to the kernel log, where the rest of the boot is: this is the
                // moment the panel stops being blank, so it is the only line in here
                // worth timestamping against the driver messages around it. The boot
                // menu logs its own progress the same way.
                flipper_ui::logline!("flipctl        first frame on the panel");
            }
            if let Some(t) = lp.key_at.take() {
                let waited = lp
                    .key_waited
                    .take()
                    .map_or("-".to_string(), |w| format!("{:.1}", w.as_secs_f32() * 1000.0));
                eprintln!(
                    "latency        key -> commit {:.1}ms (waited {waited} render {:.1} commit {:.1})",
                    t.elapsed().as_secs_f32() * 1000.0,
                    render.as_secs_f32() * 1000.0,
                    took.as_secs_f32() * 1000.0
                );
            }
            if lp.frames == 2 {
                match self.sink.as_ref() {
                    Some(sink) => {
                        eprintln!("flush path    {}", sink.flush_path());
                        eprintln!("fb format     {}", sink.format());
                    }
                    None => eprintln!("flush path    headless, browser only"),
                }
            }
            if lp.max_frames.is_some_and(|max| lp.frames >= max) {
                lp.report();
                return Ok(End::Done);
            }
        }

        Ok(End::Full)
    }
}
