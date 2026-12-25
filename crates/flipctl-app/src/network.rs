//! The network row, kept current as links come up and go down.
//!
//! rtnetlink's link group says so whenever an interface appears, goes or changes
//! carrier: a cable plugged in, Wi-Fi joining, a phone starting to share.

pub use flipper_sys::iface::{Iface, IfaceKind};
pub use flipper_vmodel::network::*;

use crate::devices::{Signal, Watched};

/// `RTMGRP_LINK`.
const LINK: u32 = 1;

/// The interfaces with a link.
pub fn watch() -> Watched<Iface> {
    let signals = vec![Signal::Netlink {
        protocol: flipper_sys::netlink::ROUTE,
        groups: LINK,
        matters: |_| true,
    }];
    let scan = || flipper_sys::iface::scan(&flipper_sys::iface::sys());
    Watched::watch("network devices", signals, None, scan, |ifaces: &[Iface]| devices(ifaces))
}
