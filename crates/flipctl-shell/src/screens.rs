//! Copying the boot menu, the idle screen, Wi-Fi and the status bar onto Root.

#[cfg(feature = "device")]
use crate::apps::Deps;
#[cfg(feature = "device")]
use crate::dialog::KbFor;
#[cfg(feature = "device")]
use crate::panel::Key;
#[cfg(feature = "device")]
use crate::switcher::stash_front;
use crate::{menu, wifi};
#[cfg(feature = "device")]
use flipper_ui::ui::Screen;
#[cfg(feature = "device")]
use flipper_ui::FlipperKey;
#[cfg(feature = "device")]
use std::time::Duration;
#[cfg(feature = "device")]
use std::time::Instant;

/// Hand the boot menu's view to Slint.
///
/// The menu decided all of this; what is left here is the mapping onto Root's own
/// generated types, which the boot menu image cannot share because its components
/// are its own.
pub(crate) fn apply_boot(screen: &flipper_ui::ui::Root, menu: &flipper_ui::boot_menu::BootMenu) {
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
    let a = &flipper_ui::anim::LINUX_HOME_SCREEN_ANIMATION;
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
    idle: &flipper_ui::status::Idle,
    scroll: usize,
) -> usize {
    const UNKNOWN: i32 = -32768;
    screen.set_battery_temp(idle.battery_temp.unwrap_or(UNKNOWN));
    screen.set_cpu_temp(idle.cpu_temp.unwrap_or(UNKNOWN));
    screen.set_power_mw(idle.power_mw.unwrap_or(UNKNOWN));
    screen.set_hostname(idle.hostname.as_str().into());
    screen.set_profile(idle.profile.as_str().into());
    // No profiles on this machine means no row for one, and the rest moves up.
    screen.set_has_profile(flipper_ui::boot::available());
    // Desktop Computer has the animated computer and Basic the dolphin, both with the
    // widgets; every other profile keeps the readouts and the address list.
    let kind = flipper_ui::boot::icon_key(&idle.profile, "");
    show_idle_anim(screen, kind == "desktop");
    screen.set_idle_mascot(kind == "basic");
    screen.set_idle_classic(!matches!(kind, "desktop" | "basic"));
    // Clamped here as well as on a key: a cable coming out shortens the list, and a
    // window left past the end drew every line invisible and an empty screen.
    let lines = flipper_ui::idle::idle_lines(&idle.links);
    let scroll = scroll.min(flipper_ui::idle::idle_scroll_max(&lines, screen.get_links_h() as i32));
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
/// Hand the Wi-Fi page, and whichever modal is over it, to the window.
///
/// Every modal is sized around its own content, so this is where the measuring
/// happens: how many rows fit, how wide the longest name is, how tall the settings
/// came out. The Slint side is given coordinates.
/// `row_pressed` inverts the selected row of whichever modal is open.
pub(crate) fn apply_wifi(
    screen: &flipper_ui::ui::Root,
    net: &flipper_ui::net::Net,
    wifi_page: &wifi::Page,
    row_pressed: bool,
) {
    use flipper_ui::theme::metric as m;

    let (selected, modal, live, spin) =
        (wifi_page.selected, &wifi_page.modal, wifi_page.live.as_ref(), wifi_page.spin);
    let toast = wifi_page.toast.as_ref().map_or("", |(t, _)| t.as_str());
    let busy = wifi_page.op.is_some();
    let pressed = match modal {
        _ if !row_pressed => -1,
        wifi::Modal::Visible(list) | wifi::Modal::Saved(list) => list.selected,
        wifi::Modal::Details(d) => d.selected,
        wifi::Modal::None => -1,
    };

    let page = wifi::page_rows(net);
    screen.set_wifi_rows(wifi::row_model(&page));
    screen.set_wifi_selected(selected.clamp(0, (page.len() as i32 - 1).max(0)));
    screen.set_wifi_modal_spin_frame(spin);
    screen.set_wifi_modal_toast(toast.into());
    screen.set_wifi_modal_busy(busy);
    screen.set_wifi_modal_pressed(pressed);
    // Only the visible list carries a signal column and only the saved list drills
    // in, so both are off unless the modal that wants them is the one open.
    screen.set_wifi_modal_signal(false);
    screen.set_wifi_modal_chevron(false);
    screen.set_wifi_modal_loading(false);
    screen.set_wifi_modal_placeholder(Default::default());
    screen.set_wifi_modal_placeholder_centred(false);

    let place = |l: &wifi::Layout| {
        screen.set_wifi_modal_x(l.frame_x as f32);
        screen.set_wifi_modal_w(l.frame_w as f32);
        screen.set_wifi_modal_y(l.frame_y as f32);
        screen.set_wifi_modal_h(l.frame_h as f32);
        screen.set_wifi_modal_inner_top(l.inner_top as f32);
        screen.set_wifi_modal_inner_h(l.inner_h as f32);
    };

    match modal {
        wifi::Modal::None => screen.set_wifi_overlay(0),

        wifi::Modal::Visible(list) => {
            let scan = live.map(|l| l.scan.get()).unwrap_or_default();
            let count = scan.networks.len() as i32;
            let layout = wifi::visible_layout(scan.ready, count);
            let needs_scroll = count > layout.visible;
            // The last row of the viewport, which is the one that gets no rule
            // under it.
            let last = list.scroll + layout.visible - 1;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::visible_rows(
                &scan.networks,
                layout.row_w(needs_scroll),
                last,
            )));
            screen.set_wifi_modal_tab(wifi::VISIBLE_TAB.into());
            screen.set_wifi_modal_signal(true);
            // Waiting for the sweep, which is not the same as its having come back
            // with nothing: the spinner says one and the placeholder the other.
            screen.set_wifi_modal_loading(!scan.ready);
            if scan.ready && count == 0 {
                screen.set_wifi_modal_placeholder("No networks".into());
                screen.set_wifi_modal_placeholder_centred(true);
            }
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset((list.scroll * m::WIFI_ROW_PITCH) as f32);
            // This list is the one that can index by rows, since its frame is sized
            // to a whole number of them.
            screen.set_wifi_modal_bar_total(count);
            screen.set_wifi_modal_bar_visible(layout.visible);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Saved(list) => {
            let saved = live.and_then(|l| l.saved.get());
            let names = wifi::saved_names(saved.as_deref().unwrap_or_default());
            let count = names.len() as i32;
            let layout = wifi::saved_layout(&names);
            let content = wifi::saved_content_h(count);
            let needs_scroll = content > layout.inner_h;
            screen.set_wifi_net_rows(wifi::net_model(&wifi::saved_rows(
                &names,
                layout.row_w(needs_scroll),
            )));
            screen.set_wifi_modal_tab(wifi::SAVED_TAB.into());
            screen.set_wifi_modal_chevron(true);
            screen.set_wifi_modal_placeholder(match &saved {
                // Nobody has looked yet, which reads differently from having looked
                // and found none.
                None => "Loading..".into(),
                Some(_) if count == 0 => "No saved networks".into(),
                Some(_) => Default::default(),
            });
            screen.set_wifi_modal_selected(list.selected.clamp(0, (count - 1).max(0)));
            screen.set_wifi_modal_offset(list.scroll as f32);
            screen.set_wifi_modal_bar_total(content);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(list.scroll);
            place(&layout);
            screen.set_wifi_overlay(1);
        }

        wifi::Modal::Details(d) => {
            let mut view = d.view();
            let layout = wifi::detail_layout(view.content_h);
            let needs_scroll = view.content_h > layout.inner_h;
            wifi::fit_password(&mut view.rows, layout.row_w(needs_scroll));
            screen.set_wifi_detail_rows(wifi::detail_model(&view.rows));
            screen.set_wifi_modal_tab(d.title.as_str().into());
            screen.set_wifi_modal_selected(d.selected);
            screen.set_wifi_modal_offset(d.scroll as f32);
            screen.set_wifi_modal_bar_total(view.content_h);
            screen.set_wifi_modal_bar_visible(layout.inner_h);
            screen.set_wifi_modal_bar_offset(d.scroll);
            place(&layout);
            screen.set_wifi_overlay(2);
        }
    }
}

pub(crate) fn apply_status(screen: &flipper_ui::ui::Root, s: flipper_ui::Status) {
    use flipper_ui::Ethernet;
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
pub(crate) struct Home {
    /// Three cadences, by what actually moves: sensors every 5s as desktop.js
    /// does, addresses every 30s because a cable or a lease can change them, and
    /// hostname and profile once because the booted subvol cannot change without a
    /// reboot.
    pub(crate) idle: flipper_ui::status::Idle,
    /// The idle screen's address list, scrolled this many lines down.
    pub(crate) link_scroll: usize,
    pub(crate) sensor_poll: std::time::Instant,
    pub(crate) link_poll: std::time::Instant,
    /// The charger's power reading, polled only while the idle screen is up: every
    /// read is I2C on the bus the Type-C controller shares.
    pub(crate) power_live: Option<flipper_ui::watch::Watch<Option<i32>>>,
    pub(crate) hdmi_live: Option<flipper_ui::watch::Watch<String>>,
    pub(crate) talk: flipper_ui::mascot::Talk,
    pub(crate) talk_fresh: bool,
}

/// The boot menu, while it is open. All of it -- the profiles, the cursor, the
/// countdown, the popups and their actions -- lives in flipper-ui, because the
/// boot menu image draws the same screen and neither copy would stay the same as
/// the other for long. What is left here is the keyboard a rename asks for, and
/// where Back goes.
pub(crate) struct BootScreen {
    pub(crate) menu: Option<flipper_ui::boot_menu::BootMenu>,
    /// Whether what the menu has committed to -- a boot, or the reboot a factory
    /// reset of the running profile ends with -- has been acknowledged with the motor.
    pub(crate) buzzed: bool,
}

#[cfg(feature = "device")]
impl crate::panel::Shell {
    /// Closing the boot menu discards whatever it armed.
    ///
    /// An arm is a whole kernel and initrd loaded into the kexec staging area, ready
    /// for a boot that is now not happening, and the kernel holds one image at a
    /// time. Leaving it there costs that memory until something boots or arms again.
    pub(crate) fn close_boot(&mut self) {
        if let Some(menu) = self.boot_screen.menu.take() {
            if menu.holds_an_arm() && self.effects.allow("boot disarm") {
                flipper_ui::boot::disarm();
                // The same sink as everything else the boot menu says, which is
                // /dev/kmsg: the initramfs menu has no journal, and a story told
                // half in dmesg and half in the journal is one nobody finds.
                flipper_ui::logline!("boot menu      closed, disarming");
            }
        }
    }

    /// The boot menu, while it is the screen: what landed on its own, and the
    /// view it produces.
    pub(crate) fn boot_tick(&mut self) {
        if self.screen.get_screen() == Screen::Boot {
            if let Some(menu) = self.boot_screen.menu.as_mut() {
                if menu.tick() {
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
        match self.screen.get_screen() {
            Screen::Idle if self.home.power_live.is_none() => {
                self.home.power_live = Some(flipper_ui::watch::Watch::spawn(
                    "watch-power",
                    Duration::from_secs(1),
                    self.home.idle.power_mw,
                    flipper_ui::status::charger_power_mw,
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
        if self.screen.get_screen() != Screen::Idle
            && !self.home.talk_fresh
            && self.screen.get_idle_talk()
        {
            let now = started.elapsed();
            self.home.talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            self.screen.set_idle_talk(false);
            self.screen.set_idle_mouth(false);
        }
        if self.screen.get_idle_mascot() && self.screen.get_screen() == Screen::Idle {
            let now = started.elapsed();
            // The first arrival on the home screen after start opens with a greeting.
            if self.home.talk_fresh {
                self.home.talk = flipper_ui::mascot::Talk::new(now.as_millis() as u64);
                self.home.talk_fresh = false;
            }
            let v = self.home.talk.tick(now.as_millis() as u64, now.as_nanos() as u64 / 1000);
            if v.shown && v.line != self.screen.get_idle_joke().as_str() {
                eprintln!("mascot         says {:?}", v.line);
            }
            if v.shown != self.screen.get_idle_talk()
                || v.line_typed.len() + v.sub_typed.len()
                    != (self.screen.get_idle_joke_typed().len()
                        + self.screen.get_idle_joke_sub_typed().len())
                || v.mouth_open != self.screen.get_idle_mouth()
                || v.line != self.screen.get_idle_joke().as_str()
            {
                self.screen.set_idle_talk(v.shown);
                self.screen.set_idle_joke(v.line.into());
                self.screen.set_idle_joke_sub(v.sub.into());
                self.screen.set_idle_joke_typed(v.line_typed.into());
                self.screen.set_idle_joke_sub_typed(v.sub_typed.into());
                self.screen.set_idle_mouth(v.mouth_open);
            }
        }
        if self.screen.get_idle_anim() && self.screen.get_screen() == Screen::Idle {
            let frame = flipper_ui::anim::LINUX_HOME_SCREEN_ANIMATION
                .frame_at(started.elapsed().as_millis());
            if frame != self.screen.get_idle_anim_frame() {
                self.screen.set_idle_anim_frame(frame);
            }
        }
    }

    /// The status bar, when its reading changed.
    pub(crate) fn status_tick(&mut self, status: &mut flipper_ui::StatusSource) {
        if let Some(now) = status.poll() {
            #[cfg(feature = "wayland")]
            {
                // The bar an app wears over its own frame is drawn from the scene's own
                // numbers, so it is worth lifting again once they have changed.
                self.hosting.strip_for = None;
            }
            apply_status(&self.screen, now);
            // The Ethernet row follows the bar: no watcher says when a cable goes in.
            if std::ptr::eq(self.nav.stack.last().unwrap().0, &menu::NETWORK)
                && self.screen.get_screen() == Screen::Menu
            {
                menu::apply_menu(&self.screen, &menu::NETWORK, &self.net_now);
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
        self.detail_page.live = None;
        self.detail_page.parked = None;
        self.detail_page.qr = false;
        self.detail_page.eth_open = false;
        self.detail_page.eth_scroll = 0.0;
        self.wifi_page.live = None;
        self.wifi_page.op = None;
        self.wifi_page.toast = None;
        self.wifi_page.modal = wifi::Modal::None;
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
        self.nav.stack.truncate(1);
        (_, self.nav.selected, self.nav.scroll) = self.nav.stack[0];
        menu::apply_menu(&self.screen, self.nav.stack[0].0, &self.net_now);
        self.screen.set_breadcrumb("".into());
        self.screen.set_screen(Screen::Idle);
        self.window.request_redraw();
    }

    pub(crate) fn boot_key(&mut self, event: flipper_ui::KeyEvent) -> Key {
        let Some(menu) = self.boot_screen.menu.as_mut() else { return Key::Taken };
        let outcome = menu.key(event);
        // Push what the key changed. Only tick() did this before, which is
        // every landing but no key at all: the cursor moved, the popup
        // opened, and the panel went on showing the frame before it, which
        // reads exactly like a screen ignoring its buttons.
        if !matches!(outcome, flipper_ui::boot_menu::Outcome::Leave) {
            apply_boot(&self.screen, menu);
        }
        match outcome {
            flipper_ui::boot_menu::Outcome::Stay => {}
            // Back out to the menu this was opened from. The selection there
            // is left as it was: this screen never moved it, so restoring the
            // stack's copy would put the cursor wherever the last drill-in
            // happened to store.
            flipper_ui::boot_menu::Outcome::Leave => {
                self.close_boot();
                let menu = self.nav.stack.last().unwrap().0;
                menu::apply_menu(&self.screen, menu, &self.net_now);
                self.screen.set_screen(Screen::Menu);
            }
            // A rename needs a name, and the keyboard is this program's.
            flipper_ui::boot_menu::Outcome::Rename { name, label } => {
                self.keyboard.input =
                    Some(flipper_ui::keyboard::TextInput::new("Profile name", &label));
                self.keyboard.purpose = KbFor::Profile(name);
                self.keyboard.dirty = true;
                self.screen.set_screen(Screen::TextInput);
            }
        }
        Key::Taken
    }

    /// The home screen's keys, which fall through when they mean nothing here.
    pub(crate) fn idle_key(&mut self, event: flipper_ui::KeyEvent, started: Instant) -> Key {
        // Back closes the dolphin's bubble on Basic.
        if matches!(event.key, FlipperKey::Back | FlipperKey::Escape)
            && self.screen.get_idle_mascot()
        {
            let now = started.elapsed();
            if self.home.talk.close(now.as_millis() as u64, now.as_nanos() as u64 / 1000) {
                self.screen.set_idle_talk(false);
                self.screen.set_idle_mouth(false);
                self.window.request_redraw();
                return Key::Taken;
            }
        }

        // The idle screen's interface cards, which can outnumber the room for
        // them: a machine with several ports, a gadget and a VPN has more than
        // fits, so the keys move the window. How many fit comes from the screen,
        // which is where the geometry lives. Only the classic screen has them.
        if self.screen.get_idle_classic() && matches!(event.key, FlipperKey::Up | FlipperKey::Down)
        {
            let lines = flipper_ui::idle::idle_lines(&self.home.idle.links);
            let last = flipper_ui::idle::idle_scroll_max(&lines, self.screen.get_links_h() as i32);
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
