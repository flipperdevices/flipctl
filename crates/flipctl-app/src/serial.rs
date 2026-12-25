//! The serial port row, kept current as adapters come and go.
//!
//! A header UART appears or goes only with a reboot, after GPIO Header settings
//! change, so only the tty announcements are listened for.

pub use flipper_sys::serial::{SerialKind, SerialPort};
pub use flipper_vmodel::serial::*;

use crate::devices::{uevent_of, Signal, Watched, UEVENT};

pub fn watch() -> Watched<SerialPort> {
    let signals =
        vec![Signal::Netlink { protocol: UEVENT, groups: 1, matters: |m| uevent_of(m, "tty") }];
    let scan = || flipper_sys::serial::scan(&flipper_sys::serial::Sys::default());
    Watched::watch("serial ports", signals, None, scan, |ports: &[SerialPort]| devices(ports))
}
