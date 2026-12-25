//! Choosing an input device: a keyboard, a mouse, a touchpad, a gamepad.
//!
//! What `flipper_sys::input::scan` found comes in as `InputDevice`s; each is offered
//! under its own name, with the icon of what it is. An app narrows the list with a
//! `Filter`: the Flipper's own devices or plugged-in ones, and which kinds.

use flipper_data::input::{InputDevice, InputKind};
use flipper_gfx::font::ascii;

use crate::device::{numbered, Device, Kind};

/// Which devices by where they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Any,
    /// Part of the Flipper: its touchpad, its buttons.
    Internal,
    /// Plugged in or paired.
    External,
}

/// Which devices a row offers. The default offers every one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter<'a> {
    pub place: Place,
    /// Empty for every kind.
    pub kinds: &'a [InputKind],
}

impl Filter<'_> {
    fn keeps(&self, d: &InputDevice) -> bool {
        let place = match self.place {
            Place::Any => true,
            Place::Internal => d.internal,
            Place::External => !d.internal,
        };
        place && (self.kinds.is_empty() || self.kinds.contains(&d.kind))
    }
}

/// The devices `filter` keeps, the Flipper's own first, under their own names.
pub fn devices(all: &[InputDevice], filter: Filter) -> Vec<Device> {
    let mut kept: Vec<&InputDevice> = all.iter().filter(|d| filter.keeps(d)).collect();
    kept.sort_by_key(|d| !d.internal);
    numbered(
        kept.into_iter()
            .map(|d| Device {
                name: d.path.clone(),
                label: ascii(&d.name),
                kind: match d.kind {
                    InputKind::Keyboard => Kind::Keyboard,
                    InputKind::Mouse => Kind::Mouse,
                    InputKind::Touchpad => Kind::Touchpad,
                    InputKind::Gamepad => Kind::Gamepad,
                    InputKind::Buttons | InputKind::Other => Kind::Other,
                },
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(n: u32, name: &str, kind: InputKind, internal: bool) -> InputDevice {
        InputDevice { path: format!("/dev/input/event{n}"), name: name.into(), kind, internal }
    }

    fn all() -> Vec<InputDevice> {
        vec![
            dev(2, "TrackPoint Keyboard II", InputKind::Keyboard, false),
            dev(0, "Flipper Buttons", InputKind::Buttons, true),
            dev(1, "Flipper Touchpad", InputKind::Touchpad, true),
            dev(3, "USB Mouse", InputKind::Mouse, false),
            dev(4, "USB Mouse", InputKind::Mouse, false),
        ]
    }

    fn labels(devices: &[Device]) -> Vec<&str> {
        devices.iter().map(|d| d.label.as_str()).collect()
    }

    #[test]
    fn every_device_the_flippers_own_first() {
        let found = devices(&all(), Filter::default());
        assert_eq!(
            labels(&found),
            [
                "Flipper Buttons",
                "Flipper Touchpad",
                "TrackPoint Keyboard II",
                "USB Mouse",
                "USB Mouse 2"
            ]
        );
        assert_eq!(found[1].kind, Kind::Touchpad);
        assert_eq!(found[0].kind, Kind::Other);
    }

    #[test]
    fn a_filter_by_place_and_kind() {
        let pointers = [InputKind::Mouse, InputKind::Touchpad];
        let any = devices(&all(), Filter { place: Place::Any, kinds: &pointers });
        assert_eq!(labels(&any), ["Flipper Touchpad", "USB Mouse", "USB Mouse 2"]);
        let external = devices(&all(), Filter { place: Place::External, kinds: &pointers });
        assert_eq!(labels(&external), ["USB Mouse", "USB Mouse 2"]);
        let internal = devices(&all(), Filter { place: Place::Internal, kinds: &[] });
        assert_eq!(labels(&internal), ["Flipper Buttons", "Flipper Touchpad"]);
    }
}
