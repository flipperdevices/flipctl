//! The settings menu and the device's own pages.
//!
//! Advertise, the radio, nearby nodes, the region, the other toggles and
//! About: each page is one flat menu, and Run writes a page's whole set at
//! once, as the firmware takes it.

use std::time::{Duration, Instant};

use super::rows::scroll_for;
use super::{App, EditKind, Screen};
use crate::mesh::Cmd;
use crate::view;

/// How long the discovery page collects answers once the device took the request.
pub(super) const SCAN_WINDOW: Duration = Duration::from_secs(8);

impl App {
    pub(super) fn activate_setting(&mut self) {
        self.settings_row = self.set_row;
        match self.set_row {
            0 => self.start_bridge(),
            1 => self.open_screen(Screen::Advertise),
            2 => self.open_edit(EditKind::Name),
            3 => self.open_screen(Screen::Radio),
            4 => {
                self.open_screen(Screen::Discover);
                self.start_scan();
            }
            5 => self.open_screen(Screen::Regions),
            6 => self.open_screen(Screen::Other),
            7 => {
                self.open_screen(Screen::About);
                self.about = 0;
            }
            _ => {}
        }
    }

    fn open_screen(&mut self, screen: Screen) {
        self.screen = screen;
        self.set_row = 0;
        self.set_scroll = 0;
        self.arrow = 0;
    }

    /// Back from a settings page lands on the row that opened it, not the top.
    pub(super) fn back_to_settings(&mut self) {
        self.set_row = self.settings_row;
        self.set_scroll = scroll_for(self.settings_row, self.set_scroll, view::SETTINGS_ROWS);
        self.screen = Screen::Settings;
    }

    /// The radio page's Save: one write for the modulation, the power and the
    /// path hash size.
    pub(super) fn apply_radio(&mut self) {
        self.link.send(Cmd::ApplyRadio {
            freq_mhz: self.radio.freq_mhz,
            bw_khz: self.radio.bw_khz,
            sf: self.radio.sf,
            cr: self.radio.cr,
            tx_power: self.radio.tx_power,
            path_hash: self.radio.path_hash,
        });
    }

    pub(super) fn apply_other(&mut self) {
        self.link.send(Cmd::SetOther {
            auto_add: self.other.auto_add,
            telemetry_base: self.other.telemetry_base,
            telemetry_loc: self.other.telemetry_loc,
            telemetry_env: self.other.telemetry_env,
            adv_loc: self.other.adv_loc,
            multi_acks: self.other.multi_acks,
        });
    }

    /// A nearby-node scan: the page collects the answers for eight seconds
    /// from the moment the device takes the request (the radio may be busy
    /// transmitting, and only answers after that).
    pub fn start_scan(&mut self) {
        self.discovered.clear();
        self.set_row = 0;
        self.scan_until = Some(Instant::now() + SCAN_WINDOW);
        self.link.send(Cmd::DiscoverNodes);
    }

    pub fn scanning(&self) -> bool {
        self.scan_until.is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn adjust_radio(&mut self, step: i32) {
        self.arrow = if step > 0 { 2 } else { 1 };
        match self.set_row {
            0 => {
                self.radio.freq_mhz =
                    (self.radio.freq_mhz + 0.025 * f64::from(step)).clamp(150.0, 2500.0);
            }
            1 => {
                const BANDWIDTHS: [f64; 4] = [62.5, 125.0, 250.0, 500.0];
                let at = BANDWIDTHS
                    .iter()
                    .position(|bw| (bw - self.radio.bw_khz).abs() < 0.01)
                    .unwrap_or(2) as i32;
                self.radio.bw_khz = BANDWIDTHS[(at + step).rem_euclid(4) as usize];
            }
            2 => {
                self.radio.sf = (i16::from(self.radio.sf) + step as i16).clamp(5, 12) as u8;
            }
            3 => {
                self.radio.cr = (i16::from(self.radio.cr) + step as i16).clamp(5, 8) as u8;
            }
            4 => {
                self.radio.tx_power = (i16::from(self.radio.tx_power) + step as i16)
                    .clamp(-9, i16::from(self.radio.max_tx_power))
                    as i8;
            }
            5 => {
                self.radio.path_hash =
                    ((i16::from(self.radio.path_hash) - 1 + step as i16).rem_euclid(3) + 1) as u8;
            }
            _ => self.arrow = 0,
        }
    }
}
