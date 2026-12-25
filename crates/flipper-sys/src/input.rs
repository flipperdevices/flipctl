//! The input devices there are, from `/sys/class/input`.
//!
//! What a device is comes from the capability bitmaps it reports, the way udev's
//! `input_id` decides: a keyboard has letter keys, a mouse moves relatively with a
//! left button, a touchpad reports a finger at absolute positions, a gamepad has a
//! gamepad's buttons. A device on USB or Bluetooth is external; anything else is
//! part of the Flipper. Virtual devices (uinput, including the keyboard flipctl
//! types with) are not listed.

use std::fs;
use std::path::{Path, PathBuf};

pub use flipper_data::input::{InputDevice, InputKind};

const EV_KEY: usize = 1;
const EV_REL: usize = 2;
const EV_ABS: usize = 3;
const REL_X: usize = 0;
const REL_Y: usize = 1;
const ABS_X: usize = 0;
const KEY_ENTER: usize = 28;
const KEY_A: usize = 30;
const KEY_Z: usize = 44;
const KEY_SPACE: usize = 57;
const BTN_LEFT: usize = 0x110;
const BTN_JOYSTICK: usize = 0x120;
const BTN_GAMEPAD: usize = 0x130;
const BTN_TOOL_FINGER: usize = 0x145;
const INPUT_PROP_DIRECT: usize = 1;
const BUS_USB: u32 = 0x03;
const BUS_BLUETOOTH: u32 = 0x05;

pub fn sys() -> PathBuf {
    "/sys/class/input".into()
}

/// Every event device with hardware under it, sorted by node. `root` is
/// `/sys/class/input`, or a tree a test made.
pub fn scan(root: &Path) -> Vec<InputDevice> {
    let mut all: Vec<InputDevice> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter_map(|e| device(&e.path()))
        .collect();
    all.sort_by_key(|d| {
        d.path.trim_start_matches("/dev/input/event").parse::<u32>().unwrap_or(u32::MAX)
    });
    all
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// A capability bitmap as sysfs writes it: hex words, the highest first, each as
/// wide as the kernel's `long`.
fn bits(text: &str) -> Vec<u64> {
    text.split_whitespace().rev().map(|w| u64::from_str_radix(w, 16).unwrap_or(0)).collect()
}

fn has(map: &[u64], bit: usize) -> bool {
    map.get(bit / 64).is_some_and(|w| w >> (bit % 64) & 1 == 1)
}

fn device(event: &Path) -> Option<InputDevice> {
    let node = event.file_name()?.to_string_lossy().into_owned();
    let real = fs::canonicalize(event).ok()?;
    if real.to_string_lossy().contains("/virtual/") {
        return None;
    }
    let dev = event.join("device");
    let caps = |name: &str| bits(&read(dev.join("capabilities").join(name)));
    let (ev, key, rel, abs) = (caps("ev"), caps("key"), caps("rel"), caps("abs"));
    let props = bits(&read(dev.join("properties")));
    let kind = if has(&key, BTN_GAMEPAD) || has(&key, BTN_JOYSTICK) {
        InputKind::Gamepad
    } else if has(&ev, EV_ABS) && has(&abs, ABS_X) && has(&key, BTN_TOOL_FINGER) {
        if has(&props, INPUT_PROP_DIRECT) {
            InputKind::Other
        } else {
            InputKind::Touchpad
        }
    } else if has(&ev, EV_REL) && has(&rel, REL_X) && has(&rel, REL_Y) && has(&key, BTN_LEFT) {
        InputKind::Mouse
    } else if [KEY_A, KEY_Z, KEY_SPACE, KEY_ENTER].iter().all(|k| has(&key, *k)) {
        InputKind::Keyboard
    } else if has(&ev, EV_KEY) {
        InputKind::Buttons
    } else {
        InputKind::Other
    };
    let bus = u32::from_str_radix(&read(dev.join("id/bustype")), 16).unwrap_or(0);
    Some(InputDevice {
        path: format!("/dev/input/{node}"),
        name: read(dev.join("name")),
        kind,
        internal: bus != BUS_USB && bus != BUS_BLUETOOTH,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A bitmap with these bits set, as sysfs writes it.
    fn map(set: &[usize]) -> String {
        let words = set.iter().max().map_or(1, |m| m / 64 + 1);
        let mut w = vec![0u64; words];
        for b in set {
            w[b / 64] |= 1 << (b % 64);
        }
        w.iter().rev().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn devices_are_told_apart_by_what_they_send() {
        let root = std::env::temp_dir().join(format!("flipper-input-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let class = root.join("class");
        fs::create_dir_all(&class).unwrap();
        let add = |event: &str,
                   under: &str,
                   name: &str,
                   bus: &str,
                   caps: &[(&str, &[usize])],
                   props: &[usize]| {
            let input = root.join("devices").join(under);
            let real = input.join(event);
            fs::create_dir_all(&real).unwrap();
            std::os::unix::fs::symlink(&input, real.join("device")).unwrap();
            write(&input.join("name"), name);
            write(&input.join("id/bustype"), bus);
            write(&input.join("properties"), &map(props));
            for (file, set) in caps {
                write(&input.join("capabilities").join(file), &map(set));
            }
            std::os::unix::fs::symlink(&real, class.join(event)).unwrap();
        };
        let letters = [KEY_ENTER, KEY_A, KEY_Z, KEY_SPACE];
        add(
            "event0",
            "platform/mcu/input0",
            "Flipper Buttons",
            "0019",
            &[("ev", &[EV_KEY]), ("key", &[103, 108])],
            &[],
        );
        add(
            "event1",
            "platform/i2c/input1",
            "Flipper Touchpad",
            "0018",
            &[
                ("ev", &[EV_KEY, EV_ABS]),
                ("key", &[BTN_LEFT, BTN_TOOL_FINGER]),
                ("abs", &[ABS_X, 1]),
            ],
            &[0],
        );
        add(
            "event2",
            "usb/1-1/input2",
            "TrackPoint Keyboard II",
            "0003",
            &[("ev", &[EV_KEY]), ("key", &letters)],
            &[],
        );
        add(
            "event3",
            "usb/1-1/input3",
            "TrackPoint Keyboard II Mouse",
            "0003",
            &[("ev", &[EV_KEY, EV_REL]), ("key", &[BTN_LEFT]), ("rel", &[REL_X, REL_Y])],
            &[],
        );
        add(
            "event10",
            "bt/hci0/input10",
            "Xbox Wireless Controller",
            "0005",
            &[("ev", &[EV_KEY]), ("key", &[BTN_GAMEPAD])],
            &[],
        );
        add(
            "event4",
            "virtual/input/input4",
            "flipctl keyboard",
            "0006",
            &[("ev", &[EV_KEY]), ("key", &letters)],
            &[],
        );

        let found: Vec<_> =
            scan(&class).into_iter().map(|d| (d.path, d.kind, d.internal)).collect();
        assert_eq!(
            found,
            [
                ("/dev/input/event0".into(), InputKind::Buttons, true),
                ("/dev/input/event1".into(), InputKind::Touchpad, true),
                ("/dev/input/event2".into(), InputKind::Keyboard, false),
                ("/dev/input/event3".into(), InputKind::Mouse, false),
                ("/dev/input/event10".into(), InputKind::Gamepad, false),
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
