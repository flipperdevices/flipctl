//! Every key, and what it does on the page that is on.
//!
//! Escape does what its label says, as flipctl's rule has it: over the keyboard
//! it is Cancel, over a dialog it is the background, and on the app's own screens
//! the first soft key says Close. The keyboard is the framework's own screen; its
//! Save exits land here and write a message, the node name, the frequency or the
//! default region.

use super::dialog_lines;
use super::rows::scroll_for;
use super::{App, Conn, Dialog, EditKind, Screen};
use crate::mesh::Cmd;
use crate::view;
use flipctl_app::keyboard::{self, TextInput};
use flipctl_app::Key;

impl App {
    /// One key. Returns false when the app should close.
    pub fn key(&mut self, key: Key, down: bool) -> bool {
        if !down {
            if let Some(kb) = self.kb.as_mut() {
                kb.release(key.flipper());
            }
            if matches!(key, Key::Left | Key::Right) {
                self.arrow = 0;
            }
            return true;
        }
        if self.dialog.is_some() {
            let dialog = self.dialog.take().unwrap();
            match key {
                // The left slot over a dialog carries no label: Escape is the
                // background, as it is on flipctl's own screens.
                Key::Escape => flipctl_app::home(),
                // The notice about a lost link stands until the radio answers,
                // but the device list is where a swapped one is picked: Back
                // leads there.
                Key::Back if dialog.lost => {
                    self.screen = Screen::Devices;
                    self.rescan();
                }
                // Anything else leaves the notice up: it is not an answer.
                Key::Ok | Key::Run if dialog.lost => self.dialog = Some(dialog),
                Key::Back => {
                    if dialog.retry {
                        self.screen = Screen::Devices;
                        self.rescan();
                    }
                }
                Key::Ok | Key::Run => {
                    if dialog.retry {
                        self.retry();
                    }
                }
                // Any other key is not an answer: the dialog stays up.
                _ => self.dialog = Some(dialog),
            }
            return true;
        }

        if self.kb.is_some() {
            let mut exit = None;
            if let Some(kb) = self.kb.as_mut() {
                exit = kb.key(key.flipper(), true);
            }
            match exit {
                Some(keyboard::Exit::Save(text)) => {
                    self.kb = None;
                    match self.kb_edit {
                        EditKind::Message => self.send_text(&text),
                        EditKind::Name => self.save_name(&text),
                        EditKind::Frequency => self.save_frequency(&text),
                        EditKind::Region => self.save_region(&text),
                    }
                    self.kb_edit = EditKind::Message;
                }
                Some(keyboard::Exit::Cancel) => self.kb = None,
                None => {}
            }
            return true;
        }

        // On the app's own screens the first soft key says Close.
        if key == Key::Escape {
            return false;
        }

        match self.screen {
            Screen::Devices => self.key_devices(key),
            Screen::Main => self.key_main(key),
            Screen::Chat => self.key_chat(key),
            Screen::Settings => self.key_settings(key),
            Screen::About => self.key_about(key),
            Screen::Bridge => self.key_bridge(key),
            Screen::Advertise => self.key_advertise(key),
            Screen::Radio => self.key_radio(key),
            Screen::Discover => self.key_discover(key),
            Screen::Regions => self.key_regions(key),
            Screen::Other => self.key_other(key),
            Screen::Info => self.key_info(key),
        }
        true
    }

    fn key_devices(&mut self, key: Key) {
        let total = self.ports.len();
        match key {
            Key::Up if total > 0 => self.port_sel = (self.port_sel + total - 1) % total,
            Key::Down if total > 0 => self.port_sel = (self.port_sel + 1) % total,
            Key::Ok | Key::Run => self.connect_selected(),
            Key::View => self.rescan(),
            // There is nothing above the picker at startup, so Back asks the
            // system what is plugged in; once a link is up it returns to the page.
            Key::Back if self.conn == Conn::Up => self.screen = Screen::Main,
            Key::Back => self.rescan(),
            _ => {}
        }
        self.device_scroll = scroll_for(self.port_sel, self.device_scroll, total);
    }

    fn key_main(&mut self, key: Key) {
        match key {
            Key::Up => self.select_entry(-1),
            Key::Down => self.select_entry(1),
            Key::Left => self.jump_section(-1),
            Key::Right => self.jump_section(1),
            Key::Ok => self.open_selected(),
            Key::Run => {
                self.screen = Screen::Settings;
                self.set_row = 0;
                self.settings_row = 0;
            }
            Key::View => self.link.send(Cmd::Refresh),
            Key::Edit => self.open_info(),
            // The top page has nothing above it: Back sends the app to the
            // background, the way the framework treats a page with no step left.
            Key::Back => flipctl_app::leave(),
            _ => {}
        }
    }

    fn key_chat(&mut self, key: Key) {
        let max_scroll =
            self.chat.as_ref().map(|target| view::chat_scroll_max(self, target)).unwrap_or(0);
        match key {
            Key::Up => {
                if let Some(target) = self.chat.clone() {
                    if let Some(chat) = self.chats.get_mut(&target) {
                        chat.scroll = (chat.scroll + view::CHAT_SCROLL_STEP).min(max_scroll);
                    }
                }
            }
            Key::Down => {
                if let Some(target) = self.chat.clone() {
                    if let Some(chat) = self.chats.get_mut(&target) {
                        chat.scroll = (chat.scroll - view::CHAT_SCROLL_STEP).max(0);
                    }
                }
            }
            Key::Ok | Key::Run => self.open_keyboard(),
            Key::Back => {
                // The draft stays in the conversation: opening the keyboard
                // again continues the sentence rather than starting over.
                self.screen = Screen::Main;
            }
            _ => {}
        }
    }

    fn key_settings(&mut self, key: Key) {
        let total = view::SETTINGS_ROWS;
        match key {
            Key::Up => {
                self.set_row = (self.set_row + total - 1) % total;
                self.arrow = 0;
            }
            Key::Down => {
                self.set_row = (self.set_row + 1) % total;
                self.arrow = 0;
            }
            Key::Ok | Key::Run => self.activate_setting(),
            Key::Back => self.screen = Screen::Main,
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    fn key_about(&mut self, key: Key) {
        let rows = view::about_rows(self).len();
        let visible = 8;
        let max = rows.saturating_sub(visible);
        match key {
            Key::Up => self.about = self.about.saturating_sub(1),
            Key::Down => self.about = (self.about + 1).min(max),
            Key::Back => self.back_to_settings(),
            _ => {}
        }
    }

    fn key_bridge(&mut self, key: Key) {
        if key == Key::Back {
            self.leave_bridge()
        }
    }

    fn key_info(&mut self, key: Key) {
        match key {
            Key::Ok | Key::View => self.toggle_favorite(),
            Key::Back => self.screen = Screen::Main,
            _ => {}
        }
    }

    fn key_advertise(&mut self, key: Key) {
        let total = view::ADVERTISE_ROWS;
        match key {
            Key::Up => self.set_row = (self.set_row + total - 1) % total,
            Key::Down => self.set_row = (self.set_row + 1) % total,
            Key::Ok | Key::Run => {
                self.link.send(Cmd::Advert { flood: self.set_row == 0 });
            }
            Key::Back => self.back_to_settings(),
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    fn key_radio(&mut self, key: Key) {
        let total = view::RADIO_ROWS;
        match key {
            Key::Up => self.set_row = (self.set_row + total - 1) % total,
            Key::Down => self.set_row = (self.set_row + 1) % total,
            Key::Left => self.adjust_radio(-1),
            Key::Right => self.adjust_radio(1),
            Key::Ok if self.set_row == 0 => self.open_edit(EditKind::Frequency),
            Key::Ok => self.adjust_radio(1),
            Key::Run => self.apply_radio(),
            Key::Back => self.back_to_settings(),
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    fn key_discover(&mut self, key: Key) {
        let total = view::discover_count(self).max(1);
        match key {
            Key::Up => self.set_row = (self.set_row + total - 1) % total,
            Key::Down => self.set_row = (self.set_row + 1) % total,
            Key::Ok | Key::Run => self.start_scan(),
            Key::Back => {
                self.scan_until = None;
                self.back_to_settings();
            }
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    fn key_regions(&mut self, key: Key) {
        let total = view::REGION_ROWS;
        match key {
            Key::Up => self.set_row = (self.set_row + total - 1) % total,
            Key::Down => self.set_row = (self.set_row + 1) % total,
            Key::Ok | Key::Run if self.set_row == 0 => self.open_edit(EditKind::Region),
            Key::Ok | Key::Run => self.link.send(Cmd::SetDefaultScope(None)),
            Key::Back => self.back_to_settings(),
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    fn key_other(&mut self, key: Key) {
        let total = view::OTHER_ROWS;
        match key {
            Key::Up => self.set_row = (self.set_row + total - 1) % total,
            Key::Down => self.set_row = (self.set_row + 1) % total,
            Key::Ok | Key::Left | Key::Right => {
                let step = if key == Key::Left { -1 } else { 1 };
                self.arrow = if step > 0 { 2 } else { 1 };
                match self.set_row {
                    0 => self.other.auto_add = !self.other.auto_add,
                    1 => {
                        self.other.multi_acks =
                            ((i16::from(self.other.multi_acks) + step as i16).rem_euclid(4)) as u8;
                    }
                    2 => self.other.adv_loc = u8::from(self.other.adv_loc == 0),
                    _ => {}
                }
                self.apply_other();
            }
            Key::Back => self.back_to_settings(),
            _ => {}
        }
        self.set_scroll = scroll_for(self.set_row, self.set_scroll, total);
    }

    pub fn open_keyboard(&mut self) {
        let Some(target) = self.chat.clone() else {
            return;
        };
        let draft = self.chats.get(&target).map(|chat| chat.draft.clone()).unwrap_or_default();
        self.kb_edit = EditKind::Message;
        self.kb = Some(TextInput::new("Message", &draft));
    }

    /// Open the keyboard on a settings value: the node name, the frequency or
    /// the default region.
    pub fn open_edit(&mut self, kind: EditKind) {
        let (title, text) = match kind {
            EditKind::Name => ("Node name", self.name.clone()),
            EditKind::Frequency => ("Frequency MHz", format!("{:.3}", self.radio.freq_mhz)),
            EditKind::Region => ("Default Region", self.default_scope.clone().unwrap_or_default()),
            EditKind::Message => return,
        };
        self.kb_edit = kind;
        self.kb = Some(TextInput::new(title, &text));
    }

    fn save_name(&mut self, text: &str) {
        let name = text.trim();
        if name.is_empty() {
            self.dialog = Some(Dialog {
                title: "Node name".to_owned(),
                lines: dialog_lines("The name is empty."),
                retry: false,
                lost: false,
            });
            return;
        }
        self.link.send(Cmd::SetName(name.to_owned()));
    }

    fn save_frequency(&mut self, text: &str) {
        match text.trim().parse::<f64>() {
            Ok(value) if (150.0..=2500.0).contains(&value) => self.radio.freq_mhz = value,
            _ => {
                self.dialog = Some(Dialog {
                    title: "Frequency".to_owned(),
                    lines: dialog_lines("Enter 150 to 2500 MHz."),
                    retry: false,
                    lost: false,
                });
            }
        }
    }

    fn save_region(&mut self, text: &str) {
        let name = text.trim();
        self.link.send(Cmd::SetDefaultScope(if name.is_empty() {
            None
        } else {
            Some(name.to_owned())
        }));
    }
}
