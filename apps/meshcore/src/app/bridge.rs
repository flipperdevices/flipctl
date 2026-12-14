//! The phone bridge page: the bridge's lifetime as the page holds it.
//!
//! The USB radio's port is the MeshCore session's, so starting the bridge
//! stops the session first and the bridge opens the port when the worker says
//! it has let go. Back gives the port back.

use super::dialog_lines;
use super::{App, Conn, Dialog, Screen};
use crate::ble_bridge;
use crate::mesh::Cmd;

impl App {
    /// The state word the bridge page shows.
    pub fn bridge_label(&self) -> String {
        if self.bridge_pending.is_some() {
            return "starting".to_owned();
        }
        match &self.bridge_status {
            Some(status) => status.state.label().to_owned(),
            None => "off".to_owned(),
        }
    }

    /// Start the BLE companion. The USB radio's port is the MeshCore session's, so
    /// the session is stopped first and the bridge opens the port when the worker
    /// says it has let go.
    pub fn start_bridge(&mut self) {
        let Some(port) = self.last_port.clone().or_else(|| self.settings.device.clone()) else {
            self.dialog = Some(Dialog {
                title: "Connect mobile app".to_owned(),
                lines: vec![
                    "No device chosen.".to_owned(),
                    "Pick one in Devices first.".to_owned(),
                ],
                retry: false,
                lost: false,
            });
            return;
        };
        self.dialog = None;
        self.bridge_pending = Some(port);
        self.screen = Screen::Bridge;
        self.conn = Conn::Idle;
        self.link.send(Cmd::Disconnect);
    }

    pub(super) fn begin_bridge(&mut self, port: String) {
        self.bridge_pending = None;
        let name = if self.name.is_empty() {
            "MeshCore-Flipper".to_owned()
        } else {
            format!("MeshCore-{}", self.name)
        };
        match ble_bridge::Bridge::start(&port, &name) {
            Ok(bridge) => {
                eprintln!("[meshcore] BLE bridge starting on {port} as {name}");
                self.bridge_status = Some(bridge.status());
                self.bridge = Some(bridge);
                self.bridge_failed_shown = false;
            }
            Err(error) => {
                eprintln!("[meshcore] BLE bridge refused: {error}");
                self.reconnect_after_bridge();
                self.dialog = Some(Dialog {
                    title: "Connect mobile app".to_owned(),
                    lines: dialog_lines(&error),
                    retry: false,
                    lost: false,
                });
            }
        }
    }

    fn reconnect_after_bridge(&mut self) {
        if let Some(port) = self.last_port.clone().or_else(|| self.settings.device.clone()) {
            self.connect_port(port);
        } else {
            self.screen = Screen::Devices;
        }
    }

    pub(super) fn stop_bridge(&mut self) {
        if let Some(bridge) = self.bridge.take() {
            bridge.stop();
        }
        self.bridge_status = None;
        self.bridge_pending = None;
        self.bridge_failed_shown = false;
    }

    /// Leaving the page gives the radio back: the phone's bridge is a visit, not
    /// a mode. The USB session reopens the port behind the settings menu.
    pub(super) fn leave_bridge(&mut self) {
        let port = self.last_port.clone().or_else(|| self.settings.device.clone());
        self.stop_bridge();
        match port {
            Some(port) => {
                self.connect_port(port);
                self.set_row = self.settings_row;
                self.screen = Screen::Settings;
            }
            None => self.screen = Screen::Devices,
        }
    }
}
