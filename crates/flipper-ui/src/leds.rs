//! The brightness of the LED groups the MCU drives that flipctl sets: Link and Power.
//! The wattmeter group is the MCU's own.
//!
//! The MCU scales every LED in a group by a group setting, 0 (off) to 255 (full),
//! which the LED driver exposes on its controller device. A change is written as it
//! is made, off the render loop, since the write goes through sudo, and saved as a
//! percentage in the metadata partition, `leds.net` and `leds.pwr`, which every
//! profile shares. flipctl puts it back on the MCU when it starts: 50% until one is
//! saved, or what an older flipctl saved in the profile's own settings, and nothing
//! when the partition cannot be read. The MCU's own menu can change the setting too,
//! with no notice to the host, so a group with nothing waiting is always read back
//! from the MCU.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;

/// Where the LED driver binds the MCU's LED controller.
const DRIVER: &str = "/sys/bus/platform/drivers/flipper-one-leds";

/// The LED groups, in the order the screen lists them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Group {
    Link,
    Power,
}

impl Group {
    pub const ALL: [Group; 2] = [Group::Link, Group::Power];

    fn file(self) -> &'static str {
        match self {
            Group::Link => "link_brightness",
            Group::Power => "power_brightness",
        }
    }

    /// Its key under `leds` in the metadata partition, holding a percentage.
    fn meta(self) -> &'static str {
        match self {
            Group::Link => "net",
            Group::Power => "pwr",
        }
    }

    /// Where an older flipctl saved it, in the profile's settings.
    fn key(self) -> &'static str {
        match self {
            Group::Link => "led_link_percent",
            Group::Power => "led_power_percent",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The controller's directory, if the driver has one with the group settings.
fn device() -> Option<PathBuf> {
    std::fs::read_dir(DRIVER)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join(Group::Link.file()).exists())
}

/// Whether this machine has the group settings at all.
pub fn available() -> bool {
    device().is_some()
}

/// A group's setting: the value waiting to be written, else the MCU's.
pub fn read(group: Group) -> Option<u8> {
    if let Some(v) = writer().held.lock().unwrap().values[group.index()] {
        return Some(v);
    }
    let text = std::fs::read_to_string(device()?.join(group.file())).ok()?;
    text.trim().parse().ok()
}

/// Write `value` for `group` and save it.
pub fn set(group: Group, value: u8) {
    hold(group, value, true);
}

/// Put the saved settings, or 50%, back on the MCU. A group already there is not
/// written, since each write costs the MCU a flash write. Reads the metadata
/// partition, which takes sudo and a fifth of a second, and waits for it at boot:
/// call it off the render loop.
pub fn restore() {
    let Some(meta) = metadata() else {
        if available() {
            eprintln!(
                "leds           cannot read the metadata partition, the MCU keeps its settings"
            );
        }
        return;
    };
    for group in Group::ALL {
        let (want, migrate) = match saved(&meta, group) {
            Some(p) => (raw(p), false),
            // A setting the profile kept goes to the partition once, from here.
            None => match crate::settings::get(group.key()).and_then(|v| v.parse::<u8>().ok()) {
                Some(p) => (raw(p), true),
                None => (raw(DEFAULT_PERCENT), false),
            },
        };
        if read(group) != Some(want) || migrate {
            hold(group, want, migrate);
        }
    }
}

/// How long `restore` waits for the controller and the metadata partition at boot.
const BOOT_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// flipmeta's exit status for a key that is not there.
const KEY_ABSENT: i32 = 2;

/// `flipmeta get leds` once the controller is there, empty when nothing is saved or
/// the machine has no flipmeta. flipmeta finds its partition by the type udev
/// records, and flipctl starts before udev has seen the disk, so a failure is
/// retried until `BOOT_WAIT` is up.
fn metadata() -> Option<String> {
    let deadline = std::time::Instant::now() + BOOT_WAIT;
    loop {
        if available() {
            if crate::boot::which("flipmeta").is_none() {
                return Some(String::new());
            }
            let out = crate::boot::tool(&["flipmeta", "get", "leds"])
                .stderr(std::process::Stdio::null())
                .output();
            if let Ok(out) = out {
                match out.status.code() {
                    Some(0) => return String::from_utf8(out.stdout).ok(),
                    Some(KEY_ABSENT) => return Some(String::new()),
                    _ => {}
                }
            }
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// A group's saved percentage out of `flipmeta get leds`.
fn saved(meta: &str, group: Group) -> Option<u8> {
    let p = crate::update::json::number(meta, group.meta())?;
    u8::try_from(p).ok().filter(|p| *p <= 100)
}

/// The percentage a group starts at until one is saved.
const DEFAULT_PERCENT: u8 = 50;

/// Hand `value` to the writer, and with `save` have it saved once written.
fn hold(group: Group, value: u8, save: bool) {
    let w = writer();
    let mut held = w.held.lock().unwrap();
    held.values[group.index()] = Some(value);
    held.save[group.index()] |= save;
    drop(held);
    w.wake.notify_one();
}

/// The setting for a percentage.
pub fn raw(percent: u8) -> u8 {
    ((u32::from(percent.min(100)) * 255 + 50) / 100) as u8
}

/// The percentage a setting shows as.
pub fn percent(raw: u8) -> u8 {
    ((u32::from(raw) * 100 + 127) / 255) as u8
}

/// The percentages left and right step through: 5% for a dim room, then tenths.
pub const STEPS: [u8; 12] = [0, 5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

/// The next step from `raw`, up or down. A value set off the steps from the
/// MCU's menu moves to the nearest step in that direction.
pub fn step(raw_now: u8, up: bool) -> u8 {
    let steps = STEPS.iter().map(|&p| raw(p));
    if up {
        steps.into_iter().find(|&s| s > raw_now).unwrap_or(raw_now)
    } else {
        steps.rev().find(|&s| s < raw_now).unwrap_or(raw_now)
    }
}

/// How a setting reads on screen.
pub fn label(raw: u8) -> String {
    if raw == 0 {
        "Off".into()
    } else {
        format!("{}%", percent(raw))
    }
}

struct Held {
    values: [Option<u8>; 2],
    /// Save the group's value once it is written.
    save: [bool; 2],
}

struct Writer {
    held: Mutex<Held>,
    wake: Condvar,
}

/// The writer, and its thread on first use.
fn writer() -> &'static Writer {
    static WRITER: OnceLock<Writer> = OnceLock::new();
    let mut fresh = false;
    let w = WRITER.get_or_init(|| {
        fresh = true;
        Writer {
            held: Mutex::new(Held { values: [None; 2], save: [false; 2] }),
            wake: Condvar::new(),
        }
    });
    if fresh {
        thread::spawn(move || flush(w));
    }
    w
}

/// Write held values, then save the ones asked to be. A value stays held until it is
/// written, so a read in between does not show the old one, and presses made during
/// a write or a save go out as one: the partition is written once a run of presses
/// settles, not once per press.
fn flush(w: &'static Writer) {
    let mut held = w.held.lock().unwrap();
    loop {
        if held.values.iter().all(Option::is_none) {
            held = w.wake.wait(held).unwrap();
            continue;
        }
        let values = held.values;
        drop(held);
        let dir = device();
        for (group, value) in Group::ALL.into_iter().zip(values) {
            let (Some(v), Some(dir)) = (value, &dir) else { continue };
            if let Err(e) = crate::system::write_sysfs(&dir.join(group.file()), &v.to_string()) {
                eprintln!("leds           {e}");
            }
        }
        held = w.held.lock().unwrap();
        let mut save = Vec::new();
        for (i, written) in values.iter().enumerate() {
            if held.values[i] != *written {
                continue;
            }
            held.values[i] = None;
            if let Some(v) = written.filter(|_| std::mem::take(&mut held.save[i])) {
                save.push((Group::ALL[i], v));
            }
        }
        drop(held);
        for (group, v) in save {
            let key = format!("leds.{}", group.meta());
            let p = percent(v).to_string();
            if crate::boot::sudo(&["flipmeta", "set", "--json", &key, &p]).is_none() {
                eprintln!("leds           cannot save {key} in the metadata partition");
            }
        }
        held = w.held.lock().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_tenths() {
        let mut at = 0;
        let mut seen = vec![label(at)];
        while step(at, true) != at {
            at = step(at, true);
            seen.push(label(at));
        }
        assert_eq!(
            seen,
            ["Off", "5%", "10%", "20%", "30%", "40%", "50%", "60%", "70%", "80%", "90%", "100%"]
        );
        assert_eq!(at, 255);
        assert_eq!(step(0, false), 0);
    }

    #[test]
    fn off_step_value_moves_to_the_next_step() {
        assert_eq!(label(140), "55%");
        assert_eq!(label(step(140, true)), "60%");
        assert_eq!(label(step(140, false)), "50%");
    }

    #[test]
    fn the_saved_percentages_are_read_out_of_the_metadata() {
        let meta = r#"{ "net": 30, "pwr": 100 }"#;
        assert_eq!(saved(meta, Group::Link), Some(30));
        assert_eq!(saved(meta, Group::Power), Some(100));
        assert_eq!(saved(r#"{ "net": 300 }"#, Group::Link), None);
        assert_eq!(saved("", Group::Power), None);
    }

    #[test]
    fn round_trips() {
        for p in STEPS {
            assert_eq!(percent(raw(p)), p);
        }
    }
}
