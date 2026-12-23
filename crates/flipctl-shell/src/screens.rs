//! Copying the boot menu, the idle screen, Wi-Fi and the status bar onto Root.

#[cfg(feature = "device")]
use crate::apps::Deps;
#[cfg(feature = "device")]
use crate::dialog::KbFor;
#[cfg(feature = "device")]
use crate::menu;
#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use crate::switcher::stash_front;
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
use flipper_vmodel::idle::Face;
#[cfg(feature = "device")]
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

/// Hand the boot menu's view to Slint.
///
/// The menu decided all of this; what is left here is the mapping onto Root's own
/// generated types, which the boot menu image cannot share because its components
/// are its own.
#[cfg(feature = "device")]
pub(crate) fn apply_boot(
    screen: &flipper_ui::ui::Root,
    menu: &flipper_vmodel::boot_menu::BootMenu,
) {
    let view = menu.view();

    let rows: Vec<flipper_ui::ui::BootRow> = view
        .rows
        .iter()
        .map(|r| flipper_ui::ui::BootRow {
            label: r.label.as_str().into(),
            status: r.status.as_str().into(),
            icon: r.icon,
            icon_w: r.icon_w,
            icon_h: r.icon_h,
            auto: r.auto,
            medium: r.medium,
        })
        .collect();
    screen.set_boot_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    screen.set_boot_selected(view.selected);
    screen.set_boot_scroll(view.scroll);
    screen.set_boot_countdown(view.countdown);
    screen.set_boot_remaining(view.remaining);
    screen.set_boot_loading(view.loading);
    screen.set_boot_spin_frame(view.spin_frame);
    screen.set_boot_buttons(menu::labels(&view.buttons));

    screen.set_boot_popup_open(view.popup_open);
    screen.set_boot_popup_title(view.popup_title.as_str().into());
    screen.set_boot_popup_icon(view.popup_icon);
    // The popup header uses the larger 14x14 icons, not the row's.
    screen.set_boot_popup_icon_w(14.0);
    screen.set_boot_popup_icon_h(14.0);
    screen.set_boot_popup_size_number(view.size_num.as_str().into());
    screen.set_boot_popup_size_unit(view.size_unit.as_str().into());
    screen.set_boot_popup_show_size(view.show_size);
    screen.set_boot_popup_size_slot_w(view.size_slot_w);
    screen.set_boot_popup_w(view.popup_w);
    screen.set_boot_popup_body_h(view.popup_body_h);
    screen.set_boot_popup_scroll_total(view.popup_scroll_total);
    screen.set_boot_popup_scroll_visible(view.popup_scroll_visible);
    screen.set_boot_popup_scroll_offset(view.popup_scroll_offset);
    let lines: Vec<flipper_ui::ui::BootPopupRow> = view
        .popup_lines
        .iter()
        .map(|l| flipper_ui::ui::BootPopupRow {
            kind: l.kind,
            y: l.y,
            text: l.text.as_str().into(),
            selected: l.selected,
            heart: l.heart,
            at_start: l.at_start,
            at_end: l.at_end,
            value: l.value.as_str().into(),
        })
        .collect();
    screen.set_boot_popup_rows(slint::ModelRc::new(slint::VecModel::from(lines)));
    let message: Vec<slint::SharedString> =
        view.popup_message.iter().map(|m| m.as_str().into()).collect();
    screen.set_boot_popup_message(slint::ModelRc::new(slint::VecModel::from(message)));
    screen.set_boot_popup_hint(view.popup_button.as_str().into());
}

/// Put the Desktop animation on the idle screen, or take it away.
pub(crate) fn show_idle_anim(screen: &flipper_ui::ui::Root, on: bool) {
    let a = &flipper_vmodel::anim::LINUX_HOME_SCREEN_ANIMATION;
    screen.set_idle_anim(on);
    screen.set_idle_anim_x(a.x);
    screen.set_idle_anim_y(a.y);
    screen.set_idle_anim_w(a.w);
    screen.set_idle_anim_h(a.h);
}

/// Copy the idle screen's own fields across, with the address list scrolled to
/// `scroll` lines, and return where it ended up once clamped.
pub(crate) fn apply_idle(
    screen: &flipper_ui::ui::Root,
    idle: &flipper_sys::status::Idle,
    scroll: usize,
) -> usize {
    const UNKNOWN: i32 = -32768;
    screen.set_battery_temp(idle.battery_temp.unwrap_or(UNKNOWN));
    screen.set_cpu_temp(idle.cpu_temp.unwrap_or(UNKNOWN));
    screen.set_power_mw(idle.power_mw.unwrap_or(UNKNOWN));
    screen.set_hostname(idle.hostname.as_str().into());
    screen.set_profile(idle.profile.as_str().into());
    // No profiles on this machine means no row for one, and the rest moves up.
    screen.set_has_profile(flipper_sys::boot::available());
    let face = Face::of(&idle.profile);
    show_idle_anim(screen, face == Face::Desktop);
    screen.set_idle_mascot(face == Face::Basic);
    screen.set_idle_classic(face == Face::Classic);
    // Clamped here as well as on a key: a cable coming out shortens the list, and a
    // window left past the end drew every line invisible and an empty screen.
    let lines = flipper_vmodel::idle::idle_lines(&idle.links);
    let scroll =
        scroll.min(flipper_vmodel::idle::idle_scroll_max(&lines, screen.get_links_h() as i32));
    screen.set_link_offset(lines.get(scroll).map_or(0.0, |l| l.y as f32));
    screen.set_links(slint::ModelRc::new(slint::VecModel::from(
        lines
            .iter()
            .map(|l| flipper_ui::ui::IdleLine {
                name: l.name.as_str().into(),
                label: l.label.into(),
                value: l.value.as_str().into(),
                y: l.y as f32,
            })
            .collect::<Vec<_>>(),
    )));
    scroll
}

/// Copy a status reading into the screen's properties.
pub(crate) fn apply_status(screen: &flipper_ui::ui::Root, s: flipper_sys::Status) {
    use flipper_sys::Ethernet;
    use slint::ComponentHandle;
    let _ = screen.as_weak();
    screen.set_battery(s.battery);
    screen.set_charging(s.charging);
    screen.set_wifi_connected(s.wifi_connected);
    screen.set_wifi_quality(s.wifi_quality);
    screen.set_ethernet(match s.ethernet {
        Ethernet::Down => 0,
        Ethernet::Real => 1,
        Ethernet::Usb => 2,
    });
    screen.set_modem_available(s.modem_available);
    screen.set_access_tech(s.access_tech.into());
    screen.set_modem_quality(s.modem_quality);
}

/// The home screen: what it reads, when it next reads it, and the dolphin's line.
#[cfg(feature = "device")]
pub(crate) struct Home {
    /// Three cadences, by what actually moves: sensors every 5s as desktop.js
    /// does, addresses every 30s because a cable or a lease can change them, and
    /// hostname and profile once because the booted subvol cannot change without a
    /// reboot.
    pub(crate) idle: flipper_sys::status::Idle,
    /// The idle screen's address list, scrolled this many lines down.
    pub(crate) link_scroll: usize,
    pub(crate) sensor_poll: std::time::Instant,
    pub(crate) link_poll: std::time::Instant,
    /// The charger's power reading, polled only while the idle screen is up: every
    /// read is I2C on the bus the Type-C controller shares.
    pub(crate) power_live: Option<flipper_sys::watch::Watch<Option<i32>>>,
    pub(crate) hdmi_live: Option<flipper_sys::watch::Watch<String>>,
    pub(crate) talk: flipper_vmodel::mascot::Talk,
    pub(crate) talk_fresh: bool,
    /// What the dolphin was last shown saying, and the animation's frame.
    pub(crate) said: flipper_vmodel::mascot::View,
    pub(crate) anim_frame: i32,
}

#[cfg(feature = "device")]
impl Home {
    /// What the home screen is, by the booted profile.
    pub(crate) fn face(&self) -> Face {
        Face::of(&self.idle.profile)
    }

    /// The dolphin's bubble gone.
    fn hush(&mut self, screen: &flipper_ui::ui::Root) {
        self.said.shown = false;
        self.said.mouth_open = false;
        screen.set_idle_talk(false);
        screen.set_idle_mouth(false);
    }
}

/// The boot menu, while it is open. All of it -- the profiles, the cursor, the
/// countdown, the popups and their actions -- lives in flipper-ui, because the
/// boot menu image draws the same screen and neither copy would stay the same as
/// the other for long. What is left here is the keyboard a rename asks for, and
/// where Back goes.
#[cfg(feature = "device")]
pub(crate) struct BootScreen {
    pub(crate) menu: Option<flipper_vmodel::boot_menu::BootMenu>,
    /// What does the reading and writing the menu asks for.
    pub(crate) runner: flipper_boot::Runner,
    /// Whether what the menu has committed to -- a boot, or the reboot a factory
    /// reset of the running profile ends with -- has been acknowledged with the motor.
    pub(crate) buzzed: bool,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Closing the boot menu discards whatever it armed.
    pub(crate) fn close_boot(&mut self) {
        if let Some(menu) = self.boot_screen.menu.take() {
            if menu.holds_an_arm() && self.effects.allow("boot disarm") {
                self.boot_screen.runner.leave(&menu);
            }
        }
    }

    /// The boot menu, while it is the screen: what landed on its own, and the
    /// view it produces.
    pub(crate) fn boot_tick(&mut self) {
        if self.router.at() == Screen::Boot {
            if let Some(menu) = self.boot_screen.menu.as_mut() {
                if self.boot_screen.runner.pump(menu) {
                    apply_boot(&self.screen, menu);
                }
                // The same acknowledgement the standalone menu gives, because it
                // is the same menu and the same commitment: from here the machine
                // is on its way to another kernel. A factory reset of the running
                // profile ends the same way, by a reboot rather than a boot, and
                // the standalone menu has no running profile to reset.
                //
                // On the edge, once, not once a frame: a reboot the system manager
                // refuses puts the machine back in the menu, and the next thing it
                // commits to has its own acknowledgement.
                let view = menu.view();
                let committing = !view.booting.is_empty() || view.going_down;
                if committing != self.boot_screen.buzzed {
                    self.boot_screen.buzzed = committing;
                    if let Some(buzz) = self.buzz.as_mut().filter(|_| committing) {
                        // A step above the per-key tick and below the hardest thing
                        // the motor can do: the difference between saying "that is
                        // happening now" and startling someone.
                        buzz.play(2, 0);
                    }
                }
            }
        }
    }

    /// The home screen's sensors, power and links, each on its own cadence.
    pub(crate) fn home_tick(&mut self) {
        if self.home.sensor_poll.elapsed() >= Duration::from_secs(1) {
            self.home.sensor_poll = Instant::now();
            if self.home.idle.refresh_sensors() {
                self.home.link_scroll =
                    apply_idle(&self.screen, &self.home.idle, self.home.link_scroll);
            }
        }
        // Started on the idle screen, kept under the deck, dropped anywhere else.
        match self.router.at() {
            Screen::Idle if self.home.power_live.is_none() => {
                self.home.power_live = Some(flipper_sys::watch::Watch::spawn(
                    "watch-power",
                    Duration::from_secs(1),
                    self.home.idle.power_mw,
                    flipper_sys::status::charger_power_mw,
                ));
            }
            Screen::Idle | Screen::Switcher => {}
            _ => self.home.power_live = None,
        }
        if let Some(power) = self.home.power_live.as_ref().filter(|w| w.take_dirty()) {
            self.home.idle.power_mw = power.get();
            self.home.link_scroll =
                apply_idle(&self.screen, &self.home.idle, self.home.link_scroll);
        }
        if self.home.link_poll.elapsed() >= Duration::from_secs(3) {
            self.home.link_poll = Instant::now();
            if self.home.idle.refresh_links() {
                self.home.link_scroll =
                    apply_idle(&self.screen, &self.home.idle, self.home.link_scroll);
                eprintln!("links          {} interface(s)", self.home.idle.links.len());
            }
        }
    }

    /// The home screen's dolphin and its animation.
    pub(crate) fn mascot_tick(&mut self, started: Instant) {
        if self.router.at() != Screen::Idle && !self.home.talk_fresh && self.home.said.shown {
            let now = started.elapsed();
            self.home.talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            self.home.hush(&self.screen);
        }
        if self.home.face() == Face::Basic && self.router.at() == Screen::Idle {
            let now = started.elapsed();
            // The first arrival on the home screen after start opens with a greeting.
            if self.home.talk_fresh {
                self.home.talk = flipper_vmodel::mascot::Talk::new(now.as_millis() as u64);
                self.home.talk_fresh = false;
            }
            let v = self.home.talk.tick(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            if v.shown && v.line != self.home.said.line {
                eprintln!("mascot         says {:?}", v.line);
            }
            if v != self.home.said {
                self.home.said = v;
                self.screen.set_idle_talk(v.shown);
                self.screen.set_idle_joke(v.line.into());
                self.screen.set_idle_joke_sub(v.sub.into());
                self.screen.set_idle_joke_typed(v.line_typed.into());
                self.screen.set_idle_joke_sub_typed(v.sub_typed.into());
                self.screen.set_idle_mouth(v.mouth_open);
            }
        }
        if self.home.face() == Face::Desktop && self.router.at() == Screen::Idle {
            let frame = flipper_vmodel::anim::LINUX_HOME_SCREEN_ANIMATION
                .frame_at(started.elapsed().as_millis());
            if frame != self.home.anim_frame {
                self.home.anim_frame = frame;
                self.screen.set_idle_anim_frame(frame);
            }
        }
    }

    /// The status bar, when its reading changed.
    pub(crate) fn status_tick(&mut self, status: &mut flipper_sys::StatusSource) {
        if let Some(now) = status.poll() {
            #[cfg(feature = "wayland")]
            {
                // The bar an app wears over its own frame is drawn from the scene's own
                // numbers, so it is worth lifting again once they have changed.
                self.hosting.strip_for = None;
            }
            apply_status(&self.screen, now);
            // The Ethernet row follows the bar: no watcher says when a cable goes in.
            if std::ptr::eq(self.menu.menu(), &menu::NETWORK) && self.router.at() == Screen::Menu {
                self.menu.redraw();
                self.bind_menu();
            }
            eprintln!(
                "status         battery {}% charging={} eth={:?} wifi={} modem={}",
                now.battery, now.charging, now.ethernet, now.wifi_connected, now.modem_available
            );
        }
    }

    /// The home screen, from wherever we are: what Back would drop on the way out of
    /// each screen, dropped at once, and the menu back to its top. Esc does this from
    /// our own screens, and an app does it with `POST /home` for an Esc it leaves.
    pub(crate) fn go_home(&mut self) {
        self.close_boot();
        self.detail_page.close();
        self.wifi_page.close();
        self.app_list.path.clear();
        self.app_list.selected = 0;
        self.app_list.scroll = 0;
        self.mgr.info = None;
        // An install keeps going and its card leads back to the log, as when Back
        // leaves it; a finished one goes, with the card of a failure.
        match self.deps_view.stage.take() {
            Some(stage @ Deps::Installing(..)) if !self.deps_view.detached => {
                self.deps_view.stage = Some(stage);
                let front = self.pending_app().map(str::to_string);
                stash_front(&mut self.deck.recents, front, &self.frame);
                self.deps_view.detached = true;
            }
            Some(Deps::Done(idx, Err(_))) if !self.deps_view.detached => {
                if let Some(entry) = self.app_list.apps.get(idx as usize) {
                    self.deck.recents.close(&entry.name);
                }
            }
            Some(Deps::Done(..)) if !self.deps_view.detached => {}
            other => self.deps_view.stage = other,
        }
        self.menu.home();
        self.bind_menu();
        self.screen.set_breadcrumb("".into());
        self.router.show(&self.screen, Screen::Idle);
        self.window.request_redraw();
    }

    pub(crate) fn boot_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let Some(menu) = self.boot_screen.menu.as_mut() else { return Key::Taken };
        let outcome = menu.key(event);
        // Push what the key changed. Only tick() did this before, which is
        // every landing but no key at all: the cursor moved, the popup
        // opened, and the panel went on showing the frame before it, which
        // reads exactly like a screen ignoring its buttons.
        if !matches!(outcome, flipper_vmodel::boot_menu::Outcome::Leave) {
            apply_boot(&self.screen, menu);
        }
        match outcome {
            flipper_vmodel::boot_menu::Outcome::Stay => {}
            // Back out to the menu this was opened from. The selection there
            // is left as it was: this screen never moved it, so restoring the
            // stack's copy would put the cursor wherever the last drill-in
            // happened to store.
            flipper_vmodel::boot_menu::Outcome::Leave => {
                self.close_boot();
                self.menu_again();
            }
            // A rename needs a name, and the keyboard is this program's.
            flipper_vmodel::boot_menu::Outcome::Rename { label, .. } => {
                self.keyboard.input =
                    Some(flipper_vmodel::keyboard::TextInput::new("Profile name", &label));
                self.keyboard.purpose = KbFor::Boot;
                self.keyboard.dirty = true;
                self.router.show(&self.screen, Screen::TextInput);
            }
        }
        Key::Taken
    }

    /// The home screen's keys, which fall through when they mean nothing here.
    pub(crate) fn idle_key(&mut self, event: flipper_ui::KeyEvent, started: Instant) -> Key {
        // Back closes the dolphin's bubble on Basic.
        if matches!(event.key, FlipperKey::Back | FlipperKey::Escape)
            && self.home.face() == Face::Basic
        {
            let now = started.elapsed();
            if self.home.talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000) {
                self.home.hush(&self.screen);
                self.window.request_redraw();
                return Key::Taken;
            }
        }

        // The idle screen's interface cards, which can outnumber the room for
        // them: a machine with several ports, a gadget and a VPN has more than
        // fits, so the keys move the window. How many fit comes from the screen,
        // which is where the geometry lives. Only the classic screen has them.
        if self.home.face() == Face::Classic
            && matches!(event.key, FlipperKey::Up | FlipperKey::Down)
        {
            let lines = flipper_vmodel::idle::idle_lines(&self.home.idle.links);
            let last =
                flipper_vmodel::idle::idle_scroll_max(&lines, self.screen.get_links_h() as i32);
            self.home.link_scroll = match event.key {
                FlipperKey::Down => (self.home.link_scroll + 1).min(last),
                _ => self.home.link_scroll.saturating_sub(1),
            };
            self.screen
                .set_link_offset(lines.get(self.home.link_scroll).map_or(0.0, |l| l.y as f32));
            self.window.request_redraw();
            return Key::Taken;
        }
        Key::Passed
    }
}
