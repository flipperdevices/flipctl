//! Choosing a network: Ethernet, Wi-Fi, the modem, a phone or PC over USB.
//!
//! What `flipper_sys::iface::scan` found comes in as `Iface`s. Only an interface
//! with something at the other end is offered: a cable with no link or Wi-Fi joined
//! to nothing is nowhere to send traffic, and it comes back as soon as it is.

use flipper_data::iface::{Iface, IfaceKind};

use crate::device::{numbered, Device, Kind};

pub const ETHERNET: &str = "Ethernet";
pub const WIFI: &str = "Wi-Fi";
pub const MODEM: &str = "Modem";
pub const USB: &str = "USB";

/// The interfaces with a link, Ethernet first, as rows offer them.
pub fn devices(ifaces: &[Iface]) -> Vec<Device> {
    let mut ranked: Vec<(usize, Device)> = ifaces
        .iter()
        .filter(|i| i.carrier)
        .map(|i| {
            let (rank, label, kind) = match i.kind {
                IfaceKind::Ethernet => (0, ETHERNET, Kind::Ethernet),
                IfaceKind::Wifi => (1, WIFI, Kind::Wifi),
                IfaceKind::Modem => (2, MODEM, Kind::Modem),
                IfaceKind::Usb => (3, USB, Kind::UsbNet),
            };
            (rank, Device { name: i.name.clone(), label: label.into(), kind })
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    numbered(ranked.into_iter().map(|(_, d)| d).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(name: &str, kind: IfaceKind, carrier: bool) -> Iface {
        Iface { name: name.into(), kind, carrier }
    }

    #[test]
    fn only_interfaces_with_a_link_ethernet_first() {
        let ifaces = [
            iface("wlan0", IfaceKind::Wifi, true),
            iface("usb0", IfaceKind::Usb, false),
            iface("wwan0", IfaceKind::Modem, true),
            iface("end0", IfaceKind::Ethernet, true),
            iface("end1", IfaceKind::Ethernet, true),
        ];
        let found: Vec<_> = devices(&ifaces).into_iter().map(|d| (d.name, d.label)).collect();
        assert_eq!(
            found,
            [
                ("end0".into(), ETHERNET.into()),
                ("end1".into(), "Ethernet 2".into()),
                ("wlan0".into(), WIFI.into()),
                ("wwan0".into(), MODEM.into()),
            ]
        );
    }
}
