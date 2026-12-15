//! What the link says, applied to the state.
//!
//! `poll` drains the worker's events and `apply` is the whole reaction to each
//! one; the page polls on the clock and never blocks on the radio. A message
//! lands in its conversation the moment it arrives, on the page or not, and in
//! the module's log the same moment: the panel kills an app instead of closing
//! it, so nothing is held back for exit.

use std::time::Instant;

use super::dialog_lines;
use super::{App, Conn, Dialog, Message, Screen, SendStatus, HISTORY_LIMIT};
use crate::mesh::{Cmd, Ev, MsgTarget};
use crate::view;
use crate::{ble_bridge, ble_bridge::State as BridgeState};

impl App {
    /// Drain what the link has said. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self.link.poll() {
            self.apply(event);
            changed = true;
        }
        if let Some(bridge) = self.bridge.as_ref() {
            let status = bridge.status();
            if self.bridge_status.as_ref() != Some(&status) {
                self.bridge_status = Some(status);
                changed = true;
            }
            if let Some(ble_bridge::Status { state: BridgeState::Failed(error), .. }) =
                self.bridge_status.as_ref()
            {
                if !self.bridge_failed_shown {
                    self.bridge_failed_shown = true;
                    self.dialog = Some(Dialog {
                        title: "Connect Mobile App".to_owned(),
                        lines: dialog_lines(error),
                        retry: false,
                        lost: false,
                    });
                }
            }
        }
        if let Some(until) = self.scan_until {
            if Instant::now() >= until {
                self.scan_until = None;
                changed = true;
            }
        }
        changed
    }

    pub fn apply(&mut self, event: Ev) {
        match event {
            Ev::Opened {
                port,
                name,
                key,
                model,
                firmware,
                battery,
                max_contacts,
                max_channels,
            } => {
                eprintln!("[meshcore] connected to {name} on {port} ({model}, {firmware})");
                self.conn = Conn::Up;
                self.name = name;
                self.own_key = Some(key);
                self.model = model;
                self.firmware = firmware;
                self.battery = battery;
                self.max_contacts = max_contacts;
                self.max_channels = max_channels;
                self.last_port = Some(port.clone());
                if self.settings.device.as_deref() != Some(port.as_str()) {
                    self.settings.device = Some(port);
                    self.remember();
                }
                self.dialog = None;
            }
            Ev::ContactUri(uri) => self.info_uri = uri,
            Ev::Contacts(list) => {
                let keep = self.selected_target();
                self.contacts = list;
                self.contacts.sort_by_key(|contact| contact.name.to_lowercase());
                self.build_rows(keep);
            }
            Ev::Channels(list) => {
                let keep = self.selected_target();
                self.channels = list;
                // The module's own history, loaded once its channels say which
                // tag each slot carries: another radio has its own, and a slot
                // refilled with another channel does not inherit the old one's.
                if let Some(key) = self.own_key {
                    if self.history_key != Some(key) {
                        self.chats = crate::store::load(&key, &self.channels);
                        self.history_key = Some(key);
                    }
                }
                self.build_rows(keep);
            }
            Ev::Message { target, text, at } => {
                let target = self.resolve(target);
                let keep = self.selected_target();
                let stranger = matches!(target, MsgTarget::Prefix(_))
                    && !self.rows.iter().any(|row| row.target() == Some(&target));
                self.append_message(target, Message { text, mine: false, at, status: None });
                if stranger {
                    // A node outside the contact list speaks for the first
                    // time: give its conversation a row so it is reachable.
                    self.build_rows(keep);
                }
            }
            Ev::Sent { target, text } => {
                // A channel has no ack: the radio taking it is the end of it.
                if matches!(target, MsgTarget::Channel(_)) {
                    self.mark_send(&target, &text, SendStatus::Delivered);
                }
            }
            Ev::Ack { target, text, delivered } => {
                let status = if delivered { SendStatus::Delivered } else { SendStatus::Failed };
                self.mark_send(&target, &text, status);
            }
            Ev::AckTimeout { target, text } => self.mark_send(&target, &text, SendStatus::Failed),
            Ev::SendFailed { target, text, error } => {
                self.mark_send(&target, &text, SendStatus::Failed);
                let name = view::chat_heading(self, &target).0;
                self.dialog = Some(Dialog {
                    title: "Not sent".to_owned(),
                    lines: dialog_lines(&format!("{name}: {text}")),
                    retry: false,
                    lost: false,
                });
                self.dialog.as_mut().unwrap().lines.extend(dialog_lines(&error));
            }
            Ev::Battery(millivolts) => self.battery = Some(millivolts),
            Ev::Settings(settings) => {
                self.radio = settings.radio;
                self.other = settings.other;
                self.default_scope = settings.default_scope;
                if !settings.name.is_empty() {
                    self.name = settings.name;
                }
            }
            Ev::NameChanged(name) => {
                self.name = name;
            }
            Ev::Scope(scope) => self.default_scope = scope,
            Ev::Discovered(item) => {
                if self.scan_until.is_some() && self.screen == Screen::Discover {
                    if let Some(found) =
                        self.discovered.iter_mut().find(|found| found.key == item.key)
                    {
                        *found = item;
                    } else {
                        self.discovered.push(item);
                    }
                }
            }
            Ev::Action { what, result } => {
                if let Err(error) = result {
                    eprintln!("[meshcore] {what}: {error}");
                    if what == "discover" {
                        self.scan_until = None;
                    }
                    self.dialog = Some(Dialog {
                        title: match what {
                            "advert" => "Advertisement",
                            "radio" => "Radio settings",
                            "scope" => "Region",
                            "name" => "Node name",
                            "discover" => "Discover",
                            "favorite" => "Favorite",
                            "channel" => "Channel",
                            "other" => "Other settings",
                            _ => "Settings",
                        }
                        .to_owned(),
                        lines: dialog_lines(&error),
                        retry: false,
                        lost: false,
                    });
                } else {
                    match what {
                        "discover" => {
                            // The device took the request only once its radio
                            // was free: the answers come from here on.
                            if self.screen == Screen::Discover {
                                self.scan_until = Some(Instant::now() + super::pages::SCAN_WINDOW);
                            }
                        }
                        "advert" => {
                            self.dialog = Some(Dialog {
                                title: "Advertisement".to_owned(),
                                lines: vec!["Sent.".to_owned()],
                                retry: false,
                                lost: false,
                            });
                        }
                        "radio" => {
                            self.dialog = Some(Dialog {
                                title: "Radio settings".to_owned(),
                                lines: vec!["Saved.".to_owned()],
                                retry: false,
                                lost: false,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Ev::Reconnected => {
                self.conn = Conn::Up;
                // The notice about the drop closes itself when the link is back.
                if self.dialog.as_ref().is_some_and(|dialog| dialog.lost) {
                    self.dialog = None;
                }
                self.link.send(Cmd::Refresh);
            }
            Ev::Lost(reason) => {
                eprintln!("[meshcore] link lost: {reason}");
                self.conn = Conn::Lost(reason.clone());
                // The link reopens on its own; the notice goes when it does.
                let mut lines = dialog_lines(&reason);
                lines.extend(dialog_lines("Reconnecting..."));
                self.dialog = Some(Dialog {
                    title: "Connection lost".to_owned(),
                    lines,
                    retry: false,
                    lost: true,
                });
            }
            Ev::Failed { port, error } => {
                eprintln!("[meshcore] connect to {port} failed: {error}");
                self.conn = Conn::Failed(error.clone());
                self.last_port = Some(port.clone());
                self.dialog = Some(Dialog {
                    title: "Cannot connect".to_owned(),
                    lines: dialog_lines(&error),
                    retry: true,
                    lost: false,
                });
            }
            Ev::Disconnected => {
                eprintln!("[meshcore] disconnected");
                self.conn = Conn::Idle;
                if let Some(port) = self.bridge_pending.take() {
                    self.begin_bridge(port);
                }
            }
        }
    }

    fn resolve(&self, target: MsgTarget) -> MsgTarget {
        match target {
            MsgTarget::Prefix(prefix) => self
                .contacts
                .iter()
                .find(|contact| contact.prefix == prefix)
                .map_or(MsgTarget::Prefix(prefix), |contact| MsgTarget::Contact(contact.key)),
            other => other,
        }
    }

    fn append_message(&mut self, target: MsgTarget, message: Message) {
        // The panel kills an app instead of closing it, so the log is written
        // now, not on exit.
        if let Some(key) = &self.own_key {
            crate::store::append(key, &self.channels, &target, &message);
        }
        // The conversation counts as read only while its page is on screen:
        // `chat` stays set after Back, so a message to the last-opened chat
        // would otherwise never be marked.
        let active = self.screen == Screen::Chat && self.chat.as_ref() == Some(&target);
        if !active {
            self.chats.entry(target.clone()).or_default().unread = true;
            // The main page's row carries the star now, not on the next rebuild.
            self.build_rows(self.selected_target());
        }
        let before = if active { view::chat_height(self, &target) } else { 0 };
        {
            let chat = self.chats.entry(target.clone()).or_default();
            chat.messages.push(message);
            // The page holds the newest slice; the disk log is cut to the same
            // cap when it is read back.
            while chat.messages.len() > HISTORY_LIMIT {
                chat.messages.remove(0);
            }
        }
        if active {
            let after = view::chat_height(self, &target);
            if let Some(chat) = self.chats.get_mut(&target) {
                if chat.scroll > 0 {
                    chat.scroll += after.saturating_sub(before);
                }
            }
        }
    }

    /// The first of our messages with this text and target still in flight takes
    /// the new status: sends go out in order, so the oldest is the one answered.
    fn mark_send(&mut self, target: &MsgTarget, text: &str, status: SendStatus) {
        let mut at = None;
        if let Some(chat) = self.chats.get_mut(target) {
            if let Some(message) = chat.messages.iter_mut().find(|message| {
                message.mine && message.text == text && message.status == Some(SendStatus::Sending)
            }) {
                message.status = Some(status);
                at = Some(message.at);
            }
        }
        // The outcome goes to the log too: a kill must not turn every sent line
        // back into a failure on the next load.
        if let (Some(key), Some(at)) = (&self.own_key, at) {
            crate::store::update(key, &self.channels, target, at, text, status);
        }
    }

    /// Put text on the wire towards the open conversation, and into its history.
    pub fn send_text(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let Some(target) = self.chat.clone() else {
            return;
        };
        self.link.send(Cmd::Send { target: target.clone(), text: text.to_owned() });
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs() as u32)
            .unwrap_or(0);
        self.append_message(
            target.clone(),
            Message { text: text.to_owned(), mine: true, at, status: Some(SendStatus::Sending) },
        );
        if let Some(chat) = self.chats.get_mut(&target) {
            chat.draft.clear();
            chat.scroll = 0;
        }
    }
}
