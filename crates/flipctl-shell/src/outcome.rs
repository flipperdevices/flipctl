//! Carrying out what a screen's view model asks for.
//!
//! A view model changes only its own state. Everything else it wants, the flash, a
//! dialog, the keyboard, a screen change or something the machine has to do, comes
//! back as an `Outcome`, and this is the one place they are done.

use std::time::{Duration, Instant};

use flipper_ui::theme::timing;
use flipper_ui::ui::Screen;
use flipper_vmodel::screen::{Effect, Fetch, Outcome};

use crate::dialog::{Dialog, DialogAct, KbFor, DIALOG_MAX_LINES, DIALOG_TEXT_W, KB_WARNING_W};
use crate::panel::Shell;

impl Shell {
    pub(crate) fn run_all(&mut self, outcomes: Vec<Outcome>) {
        for outcome in outcomes {
            self.run(outcome);
        }
    }

    pub(crate) fn run(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Back => self.menu_again(),
            Outcome::Flash(key) => self.press.row(key, Instant::now() + self.flash),
            Outcome::Chevron(side) => {
                self.nav.arrow = Some((
                    side,
                    Instant::now() + Duration::from_millis(timing::CHEVRON_FLASH_MS as u64),
                ));
            }
            Outcome::Notice { lines, icon } => {
                self.modal.dialog =
                    Some(Dialog { lines, left: "", right: "", act: DialogAct::Notice(icon) });
            }
            Outcome::Passphrase { ssid, whole } => {
                self.keyboard.input = Some(flipper_vmodel::keyboard::TextInput::new(
                    &format!("Password for {ssid}"),
                    "",
                ));
                self.keyboard.purpose = KbFor::Wifi;
                // More than the keyboard's two lines can hold is read in full
                // first, over it.
                if flipper_ui::font::wrap(&whole, KB_WARNING_W, usize::MAX).len() > 2 {
                    self.modal.dialog = Some(Dialog {
                        lines: flipper_ui::font::wrap(&whole, DIALOG_TEXT_W, DIALOG_MAX_LINES),
                        left: "Back",
                        right: "",
                        act: DialogAct::None,
                    });
                }
                self.keyboard.dirty = true;
                self.router.show(&self.screen, Screen::TextInput);
            }
            Outcome::FlashSoft(key, slot) => {
                self.press.soft(key, slot, Instant::now() + self.flash)
            }
            Outcome::FlashTab(slot) => self.press.only(slot, Instant::now() + self.flash),
            Outcome::FlashButton(key, slot) => {
                self.press.button(key, slot, Instant::now() + self.flash)
            }
            Outcome::Open(place) => self.open(place),
            Outcome::Card(title) => {
                self.deck.recents.open(title, flipper_vmodel::switcher::Kind::Screen)
            }
            Outcome::Ask(ask) => self.ask(ask),
            Outcome::Moved => self.show_detail(),
            Outcome::Do(effect) => self.perform(effect),
            Outcome::Fetch(Fetch::WifiDetails(name)) => self.wifi_details(name),
            Outcome::Fetch(Fetch::Catalogue) => {
                self.catalogue = Some(flipper_sys::job::Job::once(
                    "catalogue",
                    flipper_host::catalogue::fetch_index,
                ))
            }
            // The rest are the detail page's.
            Outcome::Fetch(fetch) => {
                self.detail_feeds.follow(&self.detail_page);
                self.detail_feeds.fetch(fetch);
            }
        }
    }

    /// Something the machine has to do, if the shell's effects allow it.
    fn perform(&mut self, effect: Effect) {
        // Said whether or not it is allowed, so a test's log reads as the device's.
        match &effect {
            Effect::Reboot => eprintln!("action         reboot"),
            Effect::Shutdown => eprintln!("action         shutdown"),
            Effect::Flipctl2 => eprintln!("action         flipctl2"),
            Effect::AnimPreview(p) => eprintln!("action         led preview {}", p.label()),
            Effect::AnimReset => eprintln!("action         led animation defaults"),
            // Held for the session when it may not be saved.
            Effect::DebugMode(on) => return self.set_debug(*on),
            // Done whether or not the switch may be thrown, so a test sees what
            // would follow it.
            Effect::ModemRadio { block } => return self.modem_radio(*block),
            _ => {}
        }
        if let Some(what) = effect.what() {
            if !self.effects.allow(what) {
                return;
            }
        }
        match effect {
            Effect::WifiRadio(on) => self.net.set_wifi_enabled(on),
            Effect::WifiAutojoin { name, on } => flipper_sys::wifi::set_autoconnect(&name, on),
            Effect::Wifi(write) => self.wifi_write(write),
            Effect::Airplane(on) => {
                self.net.set_airplane(on);
                // Back on, every modem starts its search afresh.
                if !on && self.effects.allow("modem reset all") {
                    flipper_sys::modem_manager::reset_all_after(
                        flipper_sys::modem_manager::RADIO_SETTLE,
                    );
                }
            }
            Effect::DebugMode(_) | Effect::ModemRadio { .. } => {}
            Effect::ProfileUpdate => {
                if let Some(run) = self.detail_page.start_profile_update() {
                    eprintln!("action         profile update starting");
                    self.detail_feeds.run(run);
                }
            }
            Effect::ComponentUpdate => {
                if let Some(image) = self.detail_page.start_component_update() {
                    self.detail_feeds.apply(image);
                }
            }
            Effect::Led { group, value } => flipper_sys::leds::set(group, value),
            Effect::AnimStep { param, up } => {
                flipper_sys::net_leds::step(param, up);
            }
            Effect::AnimPreview(param) => flipper_sys::net_leds::preview(param),
            Effect::AnimReset => flipper_sys::net_leds::reset(),
            Effect::Reboot => {
                flipper_sys::system::reboot();
            }
            Effect::Shutdown => {
                flipper_sys::system::shutdown();
            }
            Effect::Flipctl2 => flipper_sys::old_flipctl_loader::start(),
        }
    }
}
