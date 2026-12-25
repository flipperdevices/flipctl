//! Choosing a paired Bluetooth device.
//!
//! What `flipper_sys::bluetooth::devices` found comes in as `BtDevice`s, connected
//! first; each is offered under its own name, with the icon of the class BlueZ
//! gave it. Which classes are offered is the app's: an audio app passes only
//! headphones, a game only gamepads.

use flipper_data::bluetooth::BtDevice;
use flipper_gfx::font::ascii;

use crate::device::{numbered, Device, Kind};

/// What a device of BlueZ's icon `icon` is drawn as.
pub fn kind(icon: &str) -> Kind {
    match icon {
        "audio-headphones" | "audio-headset" | "audio-card" => Kind::Headphones,
        "input-keyboard" => Kind::Keyboard,
        "input-mouse" => Kind::Mouse,
        "input-gaming" => Kind::Gamepad,
        "phone" => Kind::Phone,
        _ => Kind::Bluetooth,
    }
}

/// The devices whose kind `keep` allows, in the order given, by address.
pub fn devices(all: &[BtDevice], keep: impl Fn(Kind) -> bool) -> Vec<Device> {
    numbered(
        all.iter()
            .map(|d| Device { name: d.address.clone(), label: ascii(&d.name), kind: kind(&d.icon) })
            .filter(|d| keep(d.kind))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_by_name_with_their_class() {
        let dev = |a: &str, name: &str, icon: &str| BtDevice {
            address: a.into(),
            name: name.into(),
            icon: icon.into(),
            connected: false,
        };
        let all = [
            dev("AA", "WH-1000XM4", "audio-headphones"),
            dev("BB", "Xbox Wireless Controller", "input-gaming"),
            dev("CC", "Pixel 8", "phone"),
            dev("DD", "Thing", ""),
        ];
        let every: Vec<_> = devices(&all, |_| true).into_iter().map(|d| d.kind).collect();
        assert_eq!(every, [Kind::Headphones, Kind::Gamepad, Kind::Phone, Kind::Bluetooth]);
        let audio = devices(&all, |k| k == Kind::Headphones);
        assert_eq!(audio.len(), 1);
        assert_eq!((audio[0].name.as_str(), audio[0].label.as_str()), ("AA", "WH-1000XM4"));
    }
}
