//! Choosing a device and connecting to it.
//!
//! Reconnecting to the same board keeps the conversations; a different device
//! starts clean, because its contacts and channels are its own.

use super::{App, Conn, Screen};
use crate::devices;
use crate::mesh::Cmd;

impl App {
    pub fn connect_port(&mut self, port: String) {
        // A running bridge holds the port; a connection needs it back.
        self.stop_bridge();
        // Reconnecting to the same board keeps the conversations; a different
        // device starts clean, because its contacts and channels are its own.
        let switching = self.last_port.as_deref() != Some(port.as_str());
        self.settings.device = Some(port.clone());
        self.remember();
        self.last_port = Some(port.clone());
        self.conn = Conn::Connecting(port.clone());
        self.screen = Screen::Main;
        if switching {
            self.contacts.clear();
            self.channels.clear();
            self.chats.clear();
            self.history_key = None;
            self.chat = None;
            self.kb = None;
            self.name.clear();
            self.model.clear();
            self.firmware.clear();
            self.own_key = None;
            self.battery = None;
            self.main_sel = 0;
            self.main_scroll = 0;
        }
        self.dialog = None;
        self.build_rows(None);
        self.link.send(Cmd::Connect { port });
    }

    pub(super) fn connect_selected(&mut self) {
        if let Some(port) = self.ports.get(self.port_sel) {
            self.connect_port(port.device.to_string_lossy().into_owned());
        }
    }

    pub fn retry(&mut self) {
        if let Some(port) = self.last_port.clone() {
            self.connect_port(port);
        }
    }

    pub fn rescan(&mut self) {
        self.ports = devices::discover();
        if let Some(saved) = self.settings.device.as_deref() {
            if let Some(index) =
                self.ports.iter().position(|port| port.device.to_string_lossy() == saved)
            {
                self.port_sel = index;
            }
        }
        if self.port_sel >= self.ports.len() {
            self.port_sel = self.ports.len().saturating_sub(1);
        }
    }
}
