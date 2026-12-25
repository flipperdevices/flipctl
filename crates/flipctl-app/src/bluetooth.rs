//! The Bluetooth row, kept current from BlueZ's own signals.
//!
//! A device paired, connected, renamed or removed is a signal from BlueZ; the
//! paired devices are listed again once the burst is over.

use std::sync::mpsc;
use std::time::Duration;

use zbus::blocking::Connection;

pub use flipper_sys::bluetooth::BtDevice;
pub use flipper_vmodel::bluetooth::*;

use crate::devices::{Kind, Watched};

/// How long the signals have to stop for before listing again.
const SETTLE: Duration = Duration::from_millis(250);

/// The paired devices whose kind `keep` allows.
pub fn watch(keep: impl Fn(Kind) -> bool + 'static) -> Watched<BtDevice> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("bluetooth devices".into())
        .spawn(move || {
            let Ok(conn) = Connection::system() else { return };
            let (told, wake) = mpsc::channel();
            let listening = conn.clone();
            let _ = std::thread::Builder::new().name("bluetooth signals".into()).spawn(move || {
                let _ = flipper_sys::bluetooth::watch(&listening, || told.send(()).is_ok());
            });
            let mut last = None;
            loop {
                let now = flipper_sys::bluetooth::devices(&conn);
                if last.as_ref() != Some(&now) {
                    if tx.send(now.clone()).is_err() {
                        return;
                    }
                    last = Some(now);
                }
                if wake.recv().is_err() {
                    return;
                }
                while wake.recv_timeout(SETTLE).is_ok() {}
            }
        })
        .expect("spawn bluetooth devices");
    Watched::fed(rx, move |all: &[BtDevice]| devices(all, &keep))
}
